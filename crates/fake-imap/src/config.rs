//! Configuration of the fake: accounts, mailboxes, locale, consent behavior, token lifetime, faults.

use std::sync::Arc;
use std::time::Duration;

use crate::layout::{MessageLayout, ScanMailbox};

/// Default lifetime of a fake access token (Google's is 3,599 s).
const DEFAULT_ACCESS_TOKEN_TTL: Duration = Duration::from_secs(3599);
/// Default OAuth client id the fake accepts. Not a real Google id.
const DEFAULT_CLIENT_ID: &str = "fake-client-id";
/// Default OAuth client secret the fake accepts. Not a secret.
const DEFAULT_CLIENT_SECRET: &str = "fake-client-secret";
/// First UIDVALIDITY handed out by the default mailbox sets.
pub(crate) const BASE_UID_VALIDITY: u32 = 1000;

/// The language of Gmail's localized folder names (`[Gmail]/Tous les messages` in French).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    /// English names.
    #[default]
    En,
    /// French names.
    Fr,
}

/// What the fake authorization endpoint does with the consent request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Consent {
    /// Redirect to the loopback URI with a valid `code` and the right `state`.
    #[default]
    Approve,
    /// Redirect with `error=access_denied`.
    Deny,
    /// Redirect with a `code` and a wrong `state`.
    WrongState,
    /// Never redirect (the client must time out).
    NeverRedirect,
}

/// Whether the fake accepts the write commands of the Trash move (spec 07 section 12): `SELECT` and `UID MOVE` from
/// `\All` to `\Trash`. The default is `Off`: every write is answered `NO [CANNOT] not implemented`, as before step 7,
/// so every read-only test stays read-only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrashMoveMode {
    /// No write is served (`SELECT` and `UID MOVE` are `NO [CANNOT] not implemented`).
    #[default]
    Off,
    /// `SELECT` and `UID MOVE` are served; the capability list holds `MOVE` (Gmail's).
    On,
    /// `SELECT` is served, the capability list has no `MOVE`, and `UID MOVE` is answered `BAD` (a client that
    /// sends it anyway is a violation the oracle reports).
    OnWithoutMove,
}

impl TrashMoveMode {
    /// Whether writes are served at all.
    pub fn is_on(self) -> bool {
        self != TrashMoveMode::Off
    }
}

/// The mailbox layout of an account (see `FakeAccount::with_profile`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// INBOX, the `[Gmail]` folder and its eight special-use mailboxes.
    #[default]
    Standard,
    /// `Standard` without the `\All` mailbox (Gmail "Show in IMAP" unchecked for All Mail).
    HiddenAll,
    /// `Standard` without the `\Trash` mailbox (Gmail "Show in IMAP" unchecked for Trash): the Trash move has no
    /// destination, `LIST` lists no `\Trash`.
    HiddenTrash,
    /// `Standard` plus user labels with nesting, accents, `&`, CJK and an emoji.
    Nested,
    /// `Standard` plus this many flat user labels (`Label 00000`...): 10,000 is Gmail's label cap.
    Many(u32),
}

/// A mailbox of a fake account: its name, its `LIST` attributes and the counters `EXAMINE` and `STATUS` report.
///
/// Every counter is a plain field, so a test can set a hostile value (`messages: u32::MAX`, `uid_next: 0`,
/// `highest_modseq: Some(u64::MAX)`) to exercise a client's clamps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeMailbox {
    /// The name as listed (decoded form; the server encodes it in modified UTF-7).
    pub name: String,
    /// When set, sent verbatim on the wire instead of the modified UTF-7 form of `name` (invalid UTF-7, raw
    /// UTF-8, control characters: hostile names). `EXAMINE` and `STATUS` match this form.
    pub wire_name: Option<String>,
    /// `LIST` attributes, with their backslash (`\HasNoChildren`, `\All`...).
    pub attributes: Vec<String>,
    /// `EXISTS` (number of messages).
    pub messages: u32,
    /// `RECENT`.
    pub recent: u32,
    /// `UIDVALIDITY`.
    pub uid_validity: u32,
    /// `UIDNEXT`.
    pub uid_next: u32,
    /// `HIGHESTMODSEQ`; `None` means the mailbox never reports one.
    pub highest_modseq: Option<u64>,
    /// The generated messages `UID FETCH` serves (spec 04 section 12); `None`: the mailbox serves no message.
    pub scan: Option<Arc<ScanMailbox>>,
}

impl FakeMailbox {
    /// A selectable, empty mailbox with attribute `\HasNoChildren`, `UIDVALIDITY` 1, `UIDNEXT` 1 and a
    /// `HIGHESTMODSEQ` of 1. Input: the decoded name.
    pub fn new(name: impl Into<String>) -> FakeMailbox {
        FakeMailbox {
            name: name.into(),
            wire_name: None,
            attributes: vec!["\\HasNoChildren".to_owned()],
            messages: 0,
            recent: 0,
            uid_validity: 1,
            uid_next: 1,
            highest_modseq: Some(1),
            scan: None,
        }
    }

    /// Fills the mailbox with the generated messages of `layout`: `messages` = `exists`, `uid_next` = the
    /// layout's, `HIGHESTMODSEQ` = `10 * exists + 1`. Builds the layout (see `MessageLayout::build`).
    #[must_use]
    pub fn with_scan_layout(self, layout: MessageLayout) -> FakeMailbox {
        self.with_scan_mailbox(Arc::new(layout.build()))
    }

    /// Like `with_scan_layout` with an already built layout, shared between mailboxes and accounts.
    #[must_use]
    pub fn with_scan_mailbox(mut self, scan: Arc<ScanMailbox>) -> FakeMailbox {
        // The generated counters, not the current ones: a mutated mailbox reports its overlay at EXAMINE.
        self.messages = scan.layout().exists;
        self.uid_next = scan.layout().uid_next;
        self.highest_modseq = Some(scan.base_highest_modseq());
        self.scan = Some(scan);
        self
    }

    /// Replaces the `LIST` attributes (each with its backslash).
    #[must_use]
    pub fn with_attributes(mut self, attributes: &[&str]) -> FakeMailbox {
        self.attributes = attributes.iter().map(|a| (*a).to_owned()).collect();
        self
    }

    /// Sets the message count and the consistent counters: `UIDNEXT = n + 1`, `HIGHESTMODSEQ = 10 n + 1`.
    #[must_use]
    pub fn with_messages(mut self, n: u32) -> FakeMailbox {
        self.messages = n;
        self.uid_next = n.saturating_add(1);
        self.highest_modseq = Some(u64::from(n) * 10 + 1);
        self
    }

    /// Sets `UIDVALIDITY`.
    #[must_use]
    pub fn with_uid_validity(mut self, v: u32) -> FakeMailbox {
        self.uid_validity = v;
        self
    }

    /// Sets `UIDNEXT`.
    #[must_use]
    pub fn with_uid_next(mut self, v: u32) -> FakeMailbox {
        self.uid_next = v;
        self
    }

    /// Sets `HIGHESTMODSEQ` (`None`: the mailbox never reports one).
    #[must_use]
    pub fn with_highest_modseq(mut self, v: Option<u64>) -> FakeMailbox {
        self.highest_modseq = v;
        self
    }

    /// Sets the verbatim wire name (hostile names).
    #[must_use]
    pub fn with_wire_name(mut self, wire: impl Into<String>) -> FakeMailbox {
        self.wire_name = Some(wire.into());
        self
    }
}

/// The fake app password every account has when the fake accepts `AUTHENTICATE PLAIN` and the account sets none
/// (spec 09 D9, I78): 16 letters `a-z`, a made-up constant. It is public data of the test fake, never a real secret.
pub const FAKE_APP_PASSWORD: &str = "whosmailingtests";

/// An account the fake accepts: an address and its mailboxes (empty means "the Gmail default set" in the
/// configured locale).
#[derive(Clone, PartialEq, Eq)]
pub struct FakeAccount {
    /// The address (`user=` of the XOAUTH2 initial response); compared ASCII case-insensitively.
    pub email: String,
    /// The mailboxes; empty means `Profile::Standard` in the configured locale.
    pub mailboxes: Vec<FakeMailbox>,
    /// The app password `AUTHENTICATE PLAIN` accepts for this account (`None`: `FAKE_APP_PASSWORD`). Used only
    /// when `FakeConfig::app_passwords` is on.
    pub app_password: Option<String>,
}

impl std::fmt::Debug for FakeAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeAccount")
            .field("email", &self.email)
            .field("mailboxes", &self.mailboxes)
            .field(
                "app_password",
                &self.app_password.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl FakeAccount {
    /// An account with the standard Gmail mailbox set. Input: the address.
    pub fn new(email: impl Into<String>) -> FakeAccount {
        FakeAccount {
            email: email.into(),
            mailboxes: Vec::new(),
            app_password: None,
        }
    }

    /// Sets the app password `AUTHENTICATE PLAIN` accepts for this account (see `FakeConfig::app_passwords`).
    /// Input: the password, as the client sends it (16 letters, no spaces).
    #[must_use]
    pub fn with_app_password(mut self, password: impl Into<String>) -> FakeAccount {
        self.app_password = Some(password.into());
        self
    }

    /// An account whose mailboxes are `crate::gmail_mailboxes(locale, profile)`.
    pub fn with_profile(email: impl Into<String>, locale: Locale, profile: Profile) -> FakeAccount {
        FakeAccount {
            email: email.into(),
            mailboxes: crate::mailstore::gmail_mailboxes(locale, profile),
            app_password: None,
        }
    }

    /// Fills the `\All` mailbox with the generated messages of `layout` (see `FakeMailbox::with_scan_layout`).
    /// An account with no mailbox first gets the English Standard set; build the account with `with_profile`
    /// for another locale.
    #[must_use]
    pub fn with_scan_layout(self, layout: MessageLayout) -> FakeAccount {
        self.with_scan_mailbox(Arc::new(layout.build()))
    }

    /// Like `with_scan_layout` with an already built layout.
    #[must_use]
    pub fn with_scan_mailbox(mut self, scan: Arc<ScanMailbox>) -> FakeAccount {
        if self.mailboxes.is_empty() {
            self.mailboxes = crate::mailstore::gmail_mailboxes(Locale::En, Profile::Standard);
        }
        self.mailboxes = self
            .mailboxes
            .into_iter()
            .map(|m| {
                if m.attributes.iter().any(|a| a.eq_ignore_ascii_case("\\All")) {
                    m.with_scan_mailbox(Arc::clone(&scan))
                } else {
                    m
                }
            })
            .collect();
        self
    }

    /// Removes the `\Trash` mailbox (Gmail "Show in IMAP" unchecked for Trash): `LIST` no longer lists it and a
    /// `UID MOVE` to its name finds no destination. An account with no mailbox first gets the English Standard
    /// set. The `\All` counterpart is `Profile::HiddenAll`.
    #[must_use]
    pub fn hide_trash(mut self) -> FakeAccount {
        if self.mailboxes.is_empty() {
            self.mailboxes = crate::mailstore::gmail_mailboxes(Locale::En, Profile::Standard);
        }
        self.mailboxes.retain(|m| {
            !m.attributes
                .iter()
                .any(|a| a.eq_ignore_ascii_case("\\Trash"))
        });
        self
    }

    /// Replaces the mailboxes.
    #[must_use]
    pub fn with_mailboxes(mut self, mailboxes: Vec<FakeMailbox>) -> FakeAccount {
        self.mailboxes = mailboxes;
        self
    }
}

/// A hostile or broken behavior of the token endpoint (`Fault::Token`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TokenFault {
    /// Answer every token request with `301` to another URL (a client must not follow it).
    Redirect,
    /// Answer with a 70 KiB JSON body (over the client's 64 KiB cap).
    HugeBody,
    /// Answer `200` with a body that is not JSON.
    MalformedJson,
    /// Answer `200` and drip the body one byte at a time, slowly.
    SlowBody,
    /// Answer `400 invalid_grant` whose description repeats the token or code the client sent.
    ErrorEchoesSecret,
    /// Leave `refresh_token` out of the `authorization_code` answer.
    OmitRefreshToken,
    /// Leave `scope` out of the answers.
    OmitScope,
    /// Answer with a scope that does not include `https://mail.google.com/`.
    WrongScope,
    /// Leave `expires_in` out of the answers.
    OmitExpiresIn,
}

/// A fault the fake injects to test a client against a misbehaving server. Faults stay active until
/// `FakeGmail::set_faults` replaces them, except `Bye` (consumed by the next command) and `AuthFailures`
/// (counts down).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fault {
    /// Wait this many milliseconds before the greeting, every IMAP answer and every HTTP answer.
    Delay(u64),
    /// Close each connection (without answering) when it sends command number `n + 1`.
    DropAfter(u32),
    /// Answer the next command with `* BYE` and close.
    Bye,
    /// Refuse the next n authentications, even with a valid token.
    AuthFailures(u32),
    /// Access tokens issued from now on expire after this duration.
    TokenExpiresAfter(Duration),
    /// Send a response line of 1 MiB before every answer.
    OversizeLine,
    /// Announce a literal of 1 GiB (and send 64 KiB of it) before every answer.
    OversizeLiteral,
    /// Answer every command with a line that never ends (64 MiB at most, then close).
    EndlessLine,
    /// Send the first half of every answer, then close.
    Truncate,
    /// Send every answer one byte at a time, 100 ms apart.
    SlowLoris,
    /// Replace the greeting.
    Greeting(GreetingFault),
    /// Misbehave on the token endpoint.
    Token(TokenFault),
    /// The `UID FETCH` commands numbered `after_fetches`, `after_fetches + 1`, ... (counted over all
    /// connections, from 0, since the faults were set) get `NO [THROTTLED] Account exceeded command or
    /// bandwidth limits. (Failure)`, `count` of them; the next ones are served again.
    Throttled {
        /// Fetch commands served before the throttling starts.
        after_fetches: u32,
        /// Fetch commands refused.
        count: u32,
    },
    /// A connection that arrives while more than `over` IMAP connections are open (itself included) is
    /// answered `* BYE Too many simultaneous connections.` instead of the greeting and closed. It does not
    /// count towards `max_concurrent_connections`.
    ByeTooMany {
        /// Connections allowed at once.
        over: u32,
    },
    /// The next `times` `UID FETCH` commands that would send more than `after_messages` messages (counted over
    /// all connections) send `after_messages` complete messages, then half of the next one, cut inside its
    /// header literal, and close the connection.
    DropMidFetch {
        /// Complete messages sent before the cut.
        after_messages: u32,
        /// Commands cut (counted over all connections).
        times: u32,
    },
    /// `EXAMINE` of a scan mailbox reports this `UIDVALIDITY` from its examine number `after_examines` on
    /// (counted over all connections, from 0, since the faults were set).
    UidValidityChange {
        /// Examines that still report the real value.
        after_examines: u32,
        /// The value reported afterwards.
        new_value: u32,
    },
    /// Every `UID FETCH` response is written at about this many bytes per second.
    SlowLink {
        /// The speed (0 acts as 1).
        bytes_per_sec: u64,
    },
    /// Wait this many milliseconds before the first byte of every `UID FETCH` answer.
    FetchDelay(u64),
    /// `EXAMINE` of a scan mailbox reports `* <reported> EXISTS`, whatever the real count.
    ExistsLie {
        /// The count reported.
        reported: u32,
    },
    /// The message with this UID is served broken in every `UID FETCH` that includes it.
    PoisonUid {
        /// The UID.
        uid: u32,
        /// How it is broken.
        kind: PoisonKind,
    },
    /// The server has no CONDSTORE (spec 05 D9): the capability list lacks it, `EXAMINE` and `STATUS` carry no
    /// `HIGHESTMODSEQ` (`EXAMINE` says `[NOMODSEQ]`), `ENABLE CONDSTORE` enables nothing, no `MODSEQ` is ever
    /// sent, and a `CHANGEDSINCE` fetch is answered `BAD`.
    NoCondstore,
    /// Every `UID SEARCH UID lo:hi` answer is broken this way.
    PoisonSearch(SearchPoison),
    /// Every `UID FETCH ... (CHANGEDSINCE n)` answer is broken this way.
    PoisonChanges(ChangesPoison),
    /// Unsolicited `* n FETCH (UID u FLAGS (\Seen) MODSEQ (m))` lines (`MODSEQ` once CONDSTORE is enabled) are
    /// injected into every `UID FETCH` and `UID SEARCH` answer: after every `every`-th message of a fetch
    /// answer (an alternating UID inside and outside the window), and before and after the `* SEARCH` line
    /// (one inside, one outside). `every` of 0 acts as 1.
    UnsolicitedUpdates {
        /// Messages between two injected lines.
        every: u32,
    },
    /// Every `UID FETCH ... (UID BODYSTRUCTURE)` response is broken this way (spec 06 section 13).
    PoisonStructure(StructurePoison),
    /// The `BODYSTRUCTURE` response of the message with this UID is broken this way; it wins over
    /// `PoisonStructure` for that UID.
    PoisonStructureUid {
        /// The UID.
        uid: u32,
        /// How its response is broken.
        kind: StructurePoison,
    },
    /// Drops the connection on the `n`-th `UID MOVE` (counted from 1 over all connections since the faults were
    /// set) **before** applying it: nothing moved, no answer. `0` never matches. Needs `TrashMoveMode::On`.
    MoveDropBefore(u32),
    /// Applies the `n`-th `UID MOVE` (counted as `MoveDropBefore`), then drops the connection before the tagged
    /// answer: the client cannot know the outcome.
    MoveDropAfter(u32),
    /// Answers every `UID MOVE` with a tagged `NO [<code>] ...` and applies nothing. The code is cut to 32 ASCII
    /// letters, digits and dashes (an empty result leaves the code out). Over `MoveBad` and `MoveThrottled`.
    MoveNo(String),
    /// Answers every `UID MOVE` with a tagged `BAD` and applies nothing.
    MoveBad,
    /// Moves only the first `k` existing UIDs of the set (ascending) and answers `OK` as if all had moved.
    MovePartial(u32),
    /// Answers the first `n` `UID MOVE` commands with `NO [THROTTLED] ...` and applies nothing; the connection
    /// stays usable and the next ones are served.
    MoveThrottled(u32),
    /// Waits this many milliseconds at the start of every `UID MOVE` (before any other fault and before applying
    /// it), so a client's idle or total timeout can expire.
    MoveSlow(u64),
    /// The first `SELECT` of a scan mailbox after the faults were set gives the mailbox this `UIDVALIDITY`
    /// (for good: later `EXAMINE`s report it too), as if it changed between the client's `EXAMINE` and `SELECT`.
    /// A value of 0 does nothing.
    SelectUidValidityChange(u32),
    /// Adds one `* 1 EXPUNGE` beyond the messages that moved, to every `UID MOVE` answer (more `EXPUNGE` lines
    /// than UIDs). Nothing extra is removed.
    MoveExtraExpunge,
    /// Writes a `COPYUID` that is not canonical and not a subset of the request (`* OK [COPYUID 0
    /// 4294967295,1:00 99999999999999999999]`) in place of the honest one.
    MoveBadCopyUid,
    /// Adds 320 KiB of untagged `* OK [ALERT]` lines (1 KiB each) before the `EXPUNGE` lines of every `UID MOVE`
    /// answer: over a client's 256 KiB response cap. The move is applied.
    MoveHugeResponse,
    /// Every `UID FETCH <set> (UID X-GM-MSGID FLAGS)` answer is broken this way.
    IdsPoison(IdsPoison),
    /// The message with this UID of the examined scan mailbox is deleted (`Mutation::Delete`) once, right before
    /// the first `UID FETCH ... (UID X-GM-MSGID FLAGS)` answer after the faults were set: a deletion between plan
    /// and verification. An unknown UID does nothing.
    ExternalDelete(u32),
    /// The message with this UID is starred (`Mutation::SetFlagged(uid, true)`) once, at the same moment as
    /// `ExternalDelete`.
    ExternalStar(u32),
    /// The message with this UID becomes a draft (`Mutation::SetDraft(uid, true)`: `\Draft` in its FLAGS and
    /// the `\Draft` label) once, at the same moment as `ExternalDelete`: a draft written between plan and
    /// verification (spec 07 S7-8).
    ExternalDraft(u32),
    /// The message with this UID is starred (`Mutation::SetFlagged(uid, true)`) once, **right after the first
    /// complete ids answer that lists it**: the flag changes while the native window is open, so the first
    /// verification did not see it and the second one must (spec 07 D20). An answer that is throttled or cut does
    /// not count; a UID that no answer lists, or one deleted before, does nothing.
    ExternalStarAfterVerify(u32),
    /// A session's view of a scan mailbox is refreshed **only by a new connection** (or its own `EXAMINE` or
    /// `SELECT`): a `NOOP` neither refreshes it nor sends the pending `EXPUNGE` lines. By default (trash
    /// mode) a `NOOP` refreshes the view, as a server may do at any command (spec 07 D19, 5.4).
    ViewNewConnectionOnly,
    /// A message `UID MOVE` takes out of All Mail stays visible to every session (an ids fetch still lists it,
    /// with the flags it had) until this many milliseconds after the move was applied: a server-side delay.
    /// Cut to 60,000; `0` does nothing.
    ViewDelay(u64),
    /// The pre-authentication `CAPABILITY` leaves out `AUTH=PLAIN` (and `SASL-IR`) although the fake accepts PLAIN
    /// (`FakeConfig::app_passwords`): a client that sends the password anyway is caught by
    /// `assert_plain_only_after_capability` (spec 09 D18, I60).
    PlainNotAnnounced,
    /// Refuse the next n `AUTHENTICATE PLAIN` attempts with Gmail's `NO [ALERT] Application-specific password
    /// required` text, even with the right password.
    PlainRefuseNext(u32),
    /// The app password is revoked after n successful `AUTHENTICATE PLAIN` (counted since the faults were set):
    /// every later attempt is refused with `NO [AUTHENTICATIONFAILED]`. `0` is "revoked now".
    AppPasswordRevokedAfter(u32),
    /// After the client's response the fake sends a second `+` and waits for another line (a server that asks for
    /// more than PLAIN needs); the attempt then ends `NO`. A client must not send the password again.
    PlainTwoChallenges,
}

/// How `Fault::IdsPoison` breaks every answer of the verification fetch `UID FETCH <set> (UID X-GM-MSGID FLAGS)`
/// (spec 07 sections 6.3 and 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdsPoison {
    /// `X-GM-MSGID` is the real value plus one.
    WrongMsgId,
    /// `X-GM-MSGID` has 21 digits (over `u64`).
    HugeMsgId,
    /// The response has no `X-GM-MSGID`.
    NoMsgId,
    /// The response has no `FLAGS`.
    NoFlags,
    /// `X-GM-MSGID` appears twice in the response, the second time with another value.
    RepeatedItem,
    /// Every response is sent twice.
    DuplicateUid,
    /// A response for a UID above the set precedes the real ones.
    OutOfRangeUid,
    /// `FLAGS` holds 33 flags (a reader allows 32).
    ManyFlags,
    /// `FLAGS` holds a flag of 65 bytes (a reader allows 64).
    LongFlag,
    /// Nine unknown items follow (a reader allows eight in all).
    ExtraItems,
    /// An unsolicited `* n FETCH (UID u FLAGS (\Seen))` without `X-GM-MSGID` follows every response.
    Unsolicited,
    /// The response is not IMAP.
    Garbage,
}

/// How `Fault::PoisonStructure` and `Fault::PoisonStructureUid` break a `BODYSTRUCTURE` response (spec 06
/// section 13). Sizes are clamped (a depth to 100,000, a part count to 200,000, a literal to 8 MiB, extra items
/// to 10,000) so a test cannot make the fake allocate without bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StructurePoison {
    /// The response is not IMAP (a control byte, unbalanced parentheses, a literal marker that is not one).
    Garbage,
    /// One response line of 300 KiB made of parameters and no literal: over the client's 256 KiB line cap.
    OversizeLine,
    /// A chain of seven literals of 200 KiB (1.4 MB in all, each under the 1 MiB literal cap) in one response:
    /// over the client's 1.25 MiB response cap.
    OversizeResponse,
    /// `depth` nested multiparts (about 9 bytes each).
    DeepNest {
        /// Nesting levels.
        depth: u32,
    },
    /// A multipart of `n` minimal leaves (about 29 bytes each).
    ManyParts {
        /// Leaves.
        n: u32,
    },
    /// An attachment whose file name is a literal of `bytes` bytes.
    HugeLiteral {
        /// Length of the literal.
        bytes: u32,
    },
    /// An octet count of 21 digits (one over what a reader accepts).
    HugeNumber,
    /// The closing parenthesis of the structure is missing.
    Unbalanced,
    /// A literal of 50,000 bytes is announced, 100 bytes follow, and the connection closes.
    TruncatedLiteral,
    /// `BODYSTRUCTURE NIL`.
    Nil,
    /// The `BODYSTRUCTURE` item appears twice in the response.
    RepeatedItem,
    /// `n` unknown items follow `BODYSTRUCTURE` (a reader allows eight items in all).
    ExtraItems {
        /// Unknown items added.
        n: u32,
    },
    /// A response for a UID above the requested range precedes this message.
    OutOfRangeUid,
    /// The response is sent twice (the same UID twice in a row).
    DuplicateUid,
    /// The response has no `UID` item.
    NoUid,
}

impl StructurePoison {
    /// Whether the poisoned response is over a cap of the client's framer (a 256 KiB line, a 1 MiB literal, a
    /// 1.25 MiB response) rather than a violation the parser reports for that one message: a client is
    /// expected to fail the whole command, not to mark the row unreadable. `HugeLiteral` and `ManyParts` count
    /// when their size alone passes a cap.
    pub fn exceeds_framer_caps(self) -> bool {
        const LINE: u64 = 256 * 1024;
        const LITERAL: u64 = 1024 * 1024;
        match self {
            StructurePoison::OversizeLine | StructurePoison::OversizeResponse => true,
            StructurePoison::HugeLiteral { bytes } => u64::from(bytes) > LITERAL,
            StructurePoison::ManyParts { n } => u64::from(n) * 29 > LINE,
            StructurePoison::DeepNest { depth } => u64::from(depth) * 10 > LINE,
            _ => false,
        }
    }
}

/// How `Fault::PoisonSearch` breaks the answer of a `UID SEARCH UID lo:hi`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchPoison {
    /// No number at all, whatever the window holds (`* SEARCH`).
    Empty,
    /// Only the first half of the UIDs, a well-formed answer that hides the rest.
    Truncated,
    /// The UIDs in descending order (when there are two or more).
    Unsorted,
    /// The second UID is sent twice.
    Duplicate,
    /// A UID above the window is added at the end.
    OutOfRange,
    /// A token that is not a number follows the UIDs.
    Garbage,
    /// The answer is spread over five `* SEARCH` lines (the guard allows four).
    TooMany,
    /// The answer is correct but written one byte at a time (the first 4 KiB), so numbers and lines are cut
    /// across reads.
    SplitLine,
}

/// How `Fault::PoisonChanges` breaks the answer of a `CHANGEDSINCE` fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangesPoison {
    /// A line that is not IMAP precedes the responses.
    Garbage,
    /// A response for the UID `hi + 1` precedes the responses.
    OutOfRange,
    /// The first response carries `MODSEQ (9007199254740992)`, one above the largest value allowed (2^53 - 1).
    HugeModseq,
    /// Every response is sent twice.
    Repeat,
    /// A response without a `UID` item precedes the responses.
    NoUid,
}

/// How `Fault::PoisonUid` breaks the response of one message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PoisonKind {
    /// The header literal announces 2 GiB, 64 KiB follow, the connection closes.
    OversizeLiteral,
    /// The response is not IMAP (control byte, unbalanced parentheses, a bad literal marker).
    Garbage,
    /// The response is sent twice (the same UID twice in a row).
    DuplicateUid,
    /// A response for a UID above the requested range is sent before this message.
    OutOfRangeUid,
    /// `RFC822.SIZE` is not a number (`4x2`).
    BadNumber,
    /// An unknown item nested 7 lists deep is added; a tolerant client still accepts the message.
    UnknownItem,
}

/// A wrong greeting (`Fault::Greeting`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GreetingFault {
    /// `* BYE` instead of `* OK`.
    Bye,
    /// `* PREAUTH` instead of `* OK`.
    Preauth,
    /// A line that is not an IMAP response.
    Garbage,
}

/// Configuration of `FakeGmail::start`.
#[derive(Clone, Debug)]
pub struct FakeConfig {
    /// The accounts the fake knows; empty means one account, `a@gmail.com` (`DEFAULT_ACCOUNT`).
    pub accounts: Vec<FakeAccount>,
    /// The language of the localized folder names.
    pub locale: Locale,
    /// What the authorization endpoint does.
    pub consent: Consent,
    /// The account the simulated user picks at the consent screen. `None`: the one named by `login_hint`
    /// when it is known, else the first account. Set it to another address than the typed one to test a
    /// mismatch (XOAUTH2 is then refused).
    pub consent_account: Option<String>,
    /// Lifetime of issued access tokens.
    pub access_token_ttl: Duration,
    /// The OAuth client id the token endpoint accepts.
    pub client_id: String,
    /// The OAuth client secret the token endpoint accepts.
    pub client_secret: String,
    /// Seed of the deterministic tokens and messages.
    pub seed: u64,
    /// When set, every access token the fake issues is this exact string (a sentinel for leak tests).
    pub fixed_access_token: Option<String>,
    /// When set, every refresh token the fake issues is this exact string (a sentinel for leak tests).
    pub fixed_refresh_token: Option<String>,
    /// Whether `EXAMINE` reports `[HIGHESTMODSEQ n]` once CONDSTORE is enabled (`STATUS` always can).
    /// Whether real Gmail does is unverified (spec 03 section 6.1): both behaviors are testable.
    pub examine_reports_modseq: bool,
    /// Whether a delete (an expunge) moves `HIGHESTMODSEQ` (spec 05 section 12). Default `false`: RFC 7162 does
    /// not require it and Gmail may not do it, which is what the count gate of the sync is for.
    pub expunge_bumps_modseq: bool,
    /// Whether the write commands of the Trash move are served (spec 07 section 12). Default `Off`.
    pub trash_move: TrashMoveMode,
    /// Whether the fake accepts `AUTHENTICATE PLAIN` and announces `SASL-IR AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN` before
    /// authentication (spec 09 D9, D18). Default `false`: the capability list and every existing test are unchanged.
    pub app_passwords: bool,
}

/// The address of the account the fake knows when `FakeConfig::accounts` is empty.
pub const DEFAULT_ACCOUNT: &str = "a@gmail.com";

impl Default for FakeConfig {
    fn default() -> FakeConfig {
        FakeConfig {
            accounts: Vec::new(),
            locale: Locale::default(),
            consent: Consent::default(),
            consent_account: None,
            access_token_ttl: DEFAULT_ACCESS_TOKEN_TTL,
            client_id: DEFAULT_CLIENT_ID.to_owned(),
            client_secret: DEFAULT_CLIENT_SECRET.to_owned(),
            seed: 0,
            fixed_access_token: None,
            fixed_refresh_token: None,
            examine_reports_modseq: true,
            expunge_bumps_modseq: false,
            trash_move: TrashMoveMode::Off,
            app_passwords: false,
        }
    }
}

impl FakeConfig {
    /// Adds an account.
    #[must_use]
    pub fn account(mut self, account: FakeAccount) -> FakeConfig {
        self.accounts.push(account);
        self
    }

    /// Sets the locale of the folder names.
    #[must_use]
    pub fn locale(mut self, locale: Locale) -> FakeConfig {
        self.locale = locale;
        self
    }

    /// Sets the consent behavior.
    #[must_use]
    pub fn consent(mut self, consent: Consent) -> FakeConfig {
        self.consent = consent;
        self
    }

    /// Sets the OAuth client the token endpoint accepts.
    #[must_use]
    pub fn client(mut self, id: impl Into<String>, secret: impl Into<String>) -> FakeConfig {
        self.client_id = id.into();
        self.client_secret = secret.into();
        self
    }

    /// Makes every issued token a fixed string (sentinels for the leak tests).
    #[must_use]
    pub fn fixed_tokens(
        mut self,
        access: impl Into<String>,
        refresh: impl Into<String>,
    ) -> FakeConfig {
        self.fixed_access_token = Some(access.into());
        self.fixed_refresh_token = Some(refresh.into());
        self
    }

    /// Sets the lifetime of issued access tokens.
    #[must_use]
    pub fn token_ttl(mut self, ttl: Duration) -> FakeConfig {
        self.access_token_ttl = ttl;
        self
    }

    /// Sets the seed of the deterministic tokens and messages.
    #[must_use]
    pub fn seed(mut self, seed: u64) -> FakeConfig {
        self.seed = seed;
        self
    }

    /// Makes a delete move `HIGHESTMODSEQ` (see `expunge_bumps_modseq`).
    #[must_use]
    pub fn expunge_bumps_modseq(mut self, on: bool) -> FakeConfig {
        self.expunge_bumps_modseq = on;
        self
    }

    /// Makes the fake accept `AUTHENTICATE PLAIN` with the app password of each account (see `FakeAccount::
    /// with_app_password`, else `FAKE_APP_PASSWORD`) and announce it (see `app_passwords`).
    #[must_use]
    pub fn app_passwords(mut self, on: bool) -> FakeConfig {
        self.app_passwords = on;
        self
    }

    /// Switches the write mode of the Trash move (see `TrashMoveMode`).
    #[must_use]
    pub fn trash_move(mut self, mode: TrashMoveMode) -> FakeConfig {
        self.trash_move = mode;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_google_token_lifetime() {
        let cfg = FakeConfig::default();
        assert_eq!(cfg.access_token_ttl, Duration::from_secs(3599));
        assert_eq!(cfg.consent, Consent::Approve);
        assert_eq!(cfg.locale, Locale::En);
    }

    #[test]
    fn with_messages_keeps_counters_consistent() {
        let m = FakeMailbox::new("INBOX").with_messages(7);
        assert_eq!(m.messages, 7);
        assert_eq!(m.uid_next, 8);
        assert_eq!(m.highest_modseq, Some(71));
    }

    #[test]
    fn with_messages_saturates_uid_next() {
        let m = FakeMailbox::new("INBOX").with_messages(u32::MAX);
        assert_eq!(m.uid_next, u32::MAX);
    }
}
