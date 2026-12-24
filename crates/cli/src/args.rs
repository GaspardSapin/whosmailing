//! `clap` definitions of every command and flag (spec §7; `auth` and `imap` are spec 03 section 9).
//!
//! Values that need the model (path labels) are only split here
//! ([`LabelStep`]); they are resolved to keys by [`crate::resolve`].

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use whosmailing_model::demo::DEFAULT_SEED;
use whosmailing_model::{Axis, BoxFilter, ReadFilter, SortKey, Surface};

use crate::resolve::{LabelStep, parse_axis, parse_label_step};

/// Default number of demo / benchmark messages.
pub const DEFAULT_COUNT: u32 = 1_000_000;
/// Largest accepted `--count` / `--demo`: 50 million messages (2 GB of model
/// columns at 40 B per row). Larger values are usage errors (exit 2).
pub const MAX_COUNT: u32 = 50_000_000;
/// Default timed iterations per benchmark query.
pub const DEFAULT_ITERATIONS: u32 = 20;

/// The text of `whosmailing --version` (spec 08 section 8): version, license, source URL, notices file. Composed by
/// `build.rs`; the URL comes from `WHOSMAILING_REPOSITORY_URL` at build time, never from a versioned file.
pub const LONG_VERSION: &str = include_str!(concat!(env!("OUT_DIR"), "/long_version.txt"));

/// WhosMailing command-line interface.
///
/// Exit codes: 0 success, 1 internal error, 2 usage error, 3 store error,
/// 4 query error, 5 `bench --check` target missed, 6 authentication,
/// 7 network or TLS, 8 IMAP protocol, mailbox or refused scan, 9 scan incomplete (progress saved, rerun the same
/// command).
#[derive(Debug, Parser)]
#[command(
    name = "whosmailing",
    version,
    long_version = LONG_VERSION,
    propagate_version = true
)]
pub struct Cli {
    /// Machine-readable JSON on stdout (errors as JSON on stderr).
    #[arg(long, global = true)]
    pub json: bool,

    /// Command to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Demo data.
    Demo {
        /// Demo sub-command.
        #[command(subcommand)]
        cmd: DemoCommand,
    },
    /// Aggregate one level of the drill-down (JSON = `LevelResult`).
    Query(QueryArgs),
    /// Detail one node of a level (JSON = `NodeDetail`).
    Detail(DetailArgs),
    /// Schema version, model statistics and file size of a database.
    Info(InfoArgs),
    /// Header-parser debugging.
    Headers {
        /// Headers sub-command.
        #[command(subcommand)]
        cmd: HeadersCommand,
    },
    /// End-to-end benchmark: generate, write, reload, query, peak RSS (spec §8).
    Bench(BenchArgs),
    /// Google accounts: OAuth client, sign in, token status, sign out.
    Auth {
        /// Auth sub-command.
        #[command(subcommand)]
        cmd: AuthCommand,
    },
    /// Read-only IMAP: list the mailboxes, examine one.
    Imap {
        /// IMAP sub-command.
        #[command(subcommand)]
        cmd: ImapCommand,
    },
    /// Scan the Gmail `All Mail` folder read-only into the database (resumes by default; Ctrl-C stops cleanly).
    /// On a database whose scan is complete it syncs instead (new mail, read and label changes, deletions).
    Scan(ScanArgs),
    /// Bring a completely scanned database back in line with Gmail, read-only; refuses (exit 8) instead of ever
    /// downloading the whole mailbox.
    Sync(SyncArgs),
    /// Read the structure of the messages of a completely scanned database to find their attachments, read-only
    /// (opt-in, resumable, never the content of a message); refuses (exit 8) instead of scanning or syncing.
    Attachments(AttachmentsArgs),
    /// Move mail you selected to Gmail's Trash (never a permanent deletion): `plan` freezes a selection, `apply`
    /// verifies it read-only (a dry run) and, with `--confirm`, moves it; `status` and `discard` are local.
    Trash(TrashArgs),
    /// Internal: child process of `bench` measuring the loaded state.
    #[command(name = "__bench-load", hide = true)]
    BenchLoad(BenchLoadArgs),
}

/// `demo` sub-commands.
#[derive(Debug, Subcommand)]
pub enum DemoCommand {
    /// Generate a demo mailbox and save it to a new database.
    Generate(DemoGenerateArgs),
}

/// `demo generate` flags.
#[derive(Debug, Args)]
pub struct DemoGenerateArgs {
    /// Number of messages (1..=50,000,000).
    #[arg(long, default_value_t = DEFAULT_COUNT, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_COUNT)))]
    pub count: u32,
    /// RNG seed (decimal or 0x-prefixed hex).
    #[arg(long, default_value_t = DEFAULT_SEED, value_parser = parse_seed)]
    pub seed: u64,
    /// Database file to create.
    #[arg(long)]
    pub db: PathBuf,
    /// Replace an existing non-empty WhosMailing database: the old file is moved to the first free
    /// <db>.bak, <db>.bak.1 .. <db>.bak.100 (no backup is ever deleted).
    #[arg(long)]
    pub force: bool,
}

/// Where the model comes from: a database, or an in-memory demo.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct SourceArgs {
    /// Database file to load.
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// Instead of a database, generate an in-memory demo with this many messages
    /// (1..=50,000,000).
    #[arg(long, value_name = "COUNT", value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_COUNT)))]
    pub demo: Option<u32>,
}

/// Rectangle-area metric (`--surface`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SurfaceArg {
    /// Sum of message sizes.
    Size,
    /// Number of messages.
    Count,
}

/// Received/sent filter (`--box`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum BoxArg {
    /// Every message.
    All,
    /// Received messages only.
    Received,
    /// Sent messages only.
    Sent,
}

/// Read-state filter (`--read`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ReadArg {
    /// Every message.
    All,
    /// Unread messages only.
    Unread,
    /// Read messages only.
    Read,
}

/// Node selection and order (`--sort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SortArg {
    /// Surface metric (bytes or count, per `--surface`).
    Surface,
    /// Message count.
    Count,
    /// Bytes.
    Bytes,
    /// Last message date.
    Last,
    /// Label text.
    Label,
}

impl From<SurfaceArg> for Surface {
    fn from(v: SurfaceArg) -> Self {
        match v {
            SurfaceArg::Size => Surface::Size,
            SurfaceArg::Count => Surface::Count,
        }
    }
}

impl From<BoxArg> for BoxFilter {
    fn from(v: BoxArg) -> Self {
        match v {
            BoxArg::All => BoxFilter::All,
            BoxArg::Received => BoxFilter::Received,
            BoxArg::Sent => BoxFilter::Sent,
        }
    }
}

impl From<ReadArg> for ReadFilter {
    fn from(v: ReadArg) -> Self {
        match v {
            ReadArg::All => ReadFilter::All,
            ReadArg::Unread => ReadFilter::Unread,
            ReadArg::Read => ReadFilter::Read,
        }
    }
}

impl From<SortArg> for SortKey {
    fn from(v: SortArg) -> Self {
        match v {
            SortArg::Surface => SortKey::Surface,
            SortArg::Count => SortKey::Count,
            SortArg::Bytes => SortKey::Bytes,
            SortArg::Last => SortKey::LastDate,
            SortArg::Label => SortKey::Label,
        }
    }
}

/// Common query flags (spec §7).
#[derive(Debug, Args)]
pub struct QueryFlags {
    /// Rectangle-area metric.
    #[arg(long, value_enum, default_value_t = SurfaceArg::Size)]
    pub surface: SurfaceArg,
    /// Received/sent filter.
    #[arg(long = "box", value_enum, default_value_t = BoxArg::All)]
    pub box_filter: BoxArg,
    /// Read-state filter.
    #[arg(long, value_enum, default_value_t = ReadArg::All)]
    pub read: ReadArg,
    /// Ordered drill-down axes (domain, sender, message, year, label, subdomain).
    #[arg(
        long,
        value_delimiter = ',',
        value_parser = parse_axis,
        default_value = "domain,sender,message"
    )]
    pub group_by: Vec<Axis>,
    /// Drill-down step `<axis>=<label>` (repeatable, in drill order). Year: `2019`;
    /// Message: row id; empty label = the "unknown"/"no label" group.
    #[arg(long = "path", value_name = "AXIS=LABEL", value_parser = parse_label_step)]
    pub path: Vec<LabelStep>,
    /// Case-insensitive substring filter on the current level's labels.
    #[arg(long)]
    pub search: Option<String>,
    /// Maximum returned nodes.
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=500))]
    pub limit: u32,
    /// Node selection and order.
    #[arg(long, value_enum, default_value_t = SortArg::Surface)]
    pub sort: SortArg,
    /// Ascending order (default: descending).
    #[arg(long)]
    pub asc: bool,
}

/// `query` flags.
#[derive(Debug, Args)]
pub struct QueryArgs {
    /// Model source.
    #[command(flatten)]
    pub source: SourceArgs,
    /// Query flags.
    #[command(flatten)]
    pub query: QueryFlags,
}

/// `detail` flags.
#[derive(Debug, Args)]
pub struct DetailArgs {
    /// Model source.
    #[command(flatten)]
    pub source: SourceArgs,
    /// Query flags (the level the node belongs to).
    #[command(flatten)]
    pub query: QueryFlags,
    /// Node to detail, `<axis>=<label>`; axis must be the current level's axis.
    #[arg(long, value_name = "AXIS=LABEL", value_parser = parse_label_step)]
    pub node: LabelStep,
}

/// `info` flags.
#[derive(Debug, Args)]
pub struct InfoArgs {
    /// Database file.
    #[arg(long)]
    pub db: PathBuf,
}

/// `headers` sub-commands.
#[derive(Debug, Subcommand)]
pub enum HeadersCommand {
    /// Parse one raw header field value.
    Parse(HeadersParseArgs),
}

/// Header field to parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum FieldArg {
    /// `From` address list.
    From,
    /// `To` address list.
    To,
    /// `Date`.
    Date,
}

/// `headers parse` flags.
#[derive(Debug, Args)]
pub struct HeadersParseArgs {
    /// Field kind.
    #[arg(long, value_enum)]
    pub field: FieldArg,
    /// Raw field value (bytes after the colon).
    #[arg(long, allow_hyphen_values = true)]
    pub value: String,
}

/// `bench` flags.
#[derive(Debug, Args)]
pub struct BenchArgs {
    /// Number of demo messages (1..=50,000,000).
    #[arg(long, default_value_t = DEFAULT_COUNT, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_COUNT)))]
    pub count: u32,
    /// RNG seed (decimal or 0x-prefixed hex).
    #[arg(long, default_value_t = DEFAULT_SEED, value_parser = parse_seed)]
    pub seed: u64,
    /// Database file to write (must not exist or be empty; kept after the run).
    /// Default: a temporary file, deleted after the run unless `--keep`.
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// Keep the temporary database and print its path.
    #[arg(long)]
    pub keep: bool,
    /// Timed iterations per query and for the detail.
    #[arg(long, default_value_t = DEFAULT_ITERATIONS, value_parser = clap::value_parser!(u32).range(1..=10_000))]
    pub iterations: u32,
    /// Exit with code 5 when a target is missed.
    #[arg(long)]
    pub check: bool,
}

/// `__bench-load` flags (internal).
#[derive(Debug, Args)]
pub struct BenchLoadArgs {
    /// Database file written by `bench`.
    #[arg(long)]
    pub db: PathBuf,
    /// Timed iterations per query and for the detail.
    #[arg(long, default_value_t = DEFAULT_ITERATIONS, value_parser = clap::value_parser!(u32).range(1..=10_000))]
    pub iterations: u32,
}

/// Smallest `auth login --timeout`, in seconds (the engine's `LoginOptions::MIN_TIMEOUT`).
pub const MIN_LOGIN_TIMEOUT_SECS: u64 = 30;
/// Largest `auth login --timeout`, in seconds (the engine's `LoginOptions::MAX_TIMEOUT`).
pub const MAX_LOGIN_TIMEOUT_SECS: u64 = 900;
/// Default `auth login --timeout`, in seconds.
pub const DEFAULT_LOGIN_TIMEOUT_SECS: u64 = 300;

/// The hidden `--fake-gmail FILE` flag of every `auth` and `imap` command: the connection file written by
/// `fake-gmail`. Always parsed; honoured only by a build with the `fake-endpoints` feature, refused with exit 2
/// by every other build (`cmd::accounts::check_fake_allowed`).
#[derive(Debug, Args)]
pub struct FakeArg {
    /// Test only: point the engine at a fake Gmail described by this file.
    #[arg(long, hide = true, value_name = "FILE")]
    pub fake_gmail: Option<PathBuf>,
}

/// Where the accounts live, and the hidden fake-Gmail switch.
#[derive(Debug, Args)]
pub struct EngineArgs {
    /// Database file (default: the per-user data directory).
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// The hidden test flag.
    #[command(flatten)]
    pub fake: FakeArg,
}

/// Which account a command works on; both omitted means "the only account of the database".
#[derive(Debug, Args)]
pub struct AccountArgs {
    /// Account address.
    #[arg(long, conflicts_with = "account")]
    pub email: Option<String>,
    /// Account id, as printed by `auth status`.
    #[arg(long)]
    pub account: Option<u32>,
}

/// `auth` sub-commands.
#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Show which OAuth client resolves (environment, then file); never prints the secret.
    Client(AuthClientArgs),
    /// Sign in to a Gmail account in the default browser and save the credentials.
    Login(AuthLoginArgs),
    /// List the accounts of the database and their credentials; `--check` tests each token.
    Status(AuthStatusArgs),
    /// Revoke the access at Google and delete the local credentials.
    Logout(AuthLogoutArgs),
}

/// `auth client` flags.
#[derive(Debug, Args)]
pub struct AuthClientArgs {
    /// Validate a downloaded Desktop-app client file and save it as `oauth-client.json` in the config folder.
    #[arg(long, value_name = "FILE")]
    pub import: Option<PathBuf>,
    /// The config folder to write to instead of the user's (tests).
    #[arg(long, value_name = "DIR", hide = true, requires = "import")]
    pub config_dir: Option<PathBuf>,
    /// The hidden test flag.
    #[command(flatten)]
    pub fake: FakeArg,
}

/// `auth login` flags.
#[derive(Debug, Args)]
pub struct AuthLoginArgs {
    /// Address of the Gmail account to add.
    #[arg(long)]
    pub email: String,
    /// Do not open the browser: only print the URL.
    #[arg(long)]
    pub no_browser: bool,
    /// Seconds to wait for the browser (30..=900).
    #[arg(
        long,
        value_name = "SECS",
        default_value_t = DEFAULT_LOGIN_TIMEOUT_SECS,
        value_parser = clap::value_parser!(u64).range(MIN_LOGIN_TIMEOUT_SECS..=MAX_LOGIN_TIMEOUT_SECS)
    )]
    pub timeout: u64,
    /// Sign in with a Google app password instead of the browser: read one line (at most 256 bytes) from stdin,
    /// which must not be a terminal. The password is never an argument or an environment variable.
    #[arg(long, conflicts_with_all = ["app_password_prompt", "no_browser"])]
    pub app_password_stdin: bool,
    /// Sign in with a Google app password typed at a hidden prompt (needs a terminal).
    #[arg(long, conflicts_with_all = ["app_password_stdin", "no_browser"])]
    pub app_password_prompt: bool,
    /// Database and test switch.
    #[command(flatten)]
    pub engine: EngineArgs,
}

/// `auth status` flags.
#[derive(Debug, Args)]
pub struct AuthStatusArgs {
    /// Only this account.
    #[arg(long)]
    pub email: Option<String>,
    /// Refresh each token once to see whether it is still valid (one HTTPS round trip per account).
    #[arg(long)]
    pub check: bool,
    /// Database and test switch.
    #[command(flatten)]
    pub engine: EngineArgs,
}

/// `auth logout` flags.
#[derive(Debug, Args)]
pub struct AuthLogoutArgs {
    /// Address of the account to sign out.
    #[arg(long)]
    pub email: String,
    /// Database and test switch.
    #[command(flatten)]
    pub engine: EngineArgs,
}

/// `imap` sub-commands.
#[derive(Debug, Subcommand)]
pub enum ImapCommand {
    /// List the mailboxes of an account with their roles.
    Folders(ImapFoldersArgs),
    /// Open one mailbox read-only (`EXAMINE`) and print its counters.
    Examine(ImapExamineArgs),
}

/// `imap folders` flags.
#[derive(Debug, Args)]
pub struct ImapFoldersArgs {
    /// Account selector.
    #[command(flatten)]
    pub account: AccountArgs,
    /// Database and test switch.
    #[command(flatten)]
    pub engine: EngineArgs,
}

/// A SPECIAL-USE role (`--special-use`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SpecialUseArg {
    /// `\All`: every message.
    All,
    /// `\Archive`.
    Archive,
    /// `\Drafts`.
    Drafts,
    /// `\Flagged`.
    Flagged,
    /// `\Important`.
    Important,
    /// `\Junk`.
    Junk,
    /// `\Sent`.
    Sent,
    /// `\Trash`.
    Trash,
}

impl From<SpecialUseArg> for whosmailing_imap::SpecialUse {
    fn from(v: SpecialUseArg) -> Self {
        match v {
            SpecialUseArg::All => Self::All,
            SpecialUseArg::Archive => Self::Archive,
            SpecialUseArg::Drafts => Self::Drafts,
            SpecialUseArg::Flagged => Self::Flagged,
            SpecialUseArg::Important => Self::Important,
            SpecialUseArg::Junk => Self::Junk,
            SpecialUseArg::Sent => Self::Sent,
            SpecialUseArg::Trash => Self::Trash,
        }
    }
}

/// The mailbox to examine: a name as listed by `imap folders`, or a role.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct MailboxArgs {
    /// Mailbox name as shown by `imap folders` (`INBOX` in any case).
    #[arg(value_name = "MAILBOX")]
    pub mailbox: Option<String>,
    /// Mailbox with this role, in any language of the account.
    #[arg(long, value_enum)]
    pub special_use: Option<SpecialUseArg>,
}

/// `imap examine` flags.
#[derive(Debug, Args)]
pub struct ImapExamineArgs {
    /// Which mailbox.
    #[command(flatten)]
    pub target: MailboxArgs,
    /// Account selector.
    #[command(flatten)]
    pub account: AccountArgs,
    /// Database and test switch.
    #[command(flatten)]
    pub engine: EngineArgs,
}

/// Bytes in the `--daily-limit-mb` unit (decimal megabytes, like Gmail's 2.5 GB a day).
pub const BYTES_PER_MB: u64 = 1_000_000;
/// Default `scan --daily-limit-mb` (the scan stops at 90 % of it).
pub const DEFAULT_DAILY_LIMIT_MB: u64 = 2_500;
/// Largest `scan --daily-limit-mb`: one terabyte, so that the byte count cannot overflow.
pub const MAX_DAILY_LIMIT_MB: u64 = 1_000_000;

/// `scan` flags (spec 04 section 9.1). `--db`, the account selector, `--daily-limit-mb` and the hidden
/// `--fake-gmail` are global to `scan` and `scan status`.
#[derive(Debug, Args)]
pub struct ScanArgs {
    /// `status`: what the database says about the last scan (local, no network, no lock).
    #[command(subcommand)]
    pub cmd: Option<ScanCommand>,
    /// Account address.
    #[arg(long, global = true, conflicts_with = "account")]
    pub email: Option<String>,
    /// Account id, as printed by `auth status`.
    #[arg(long, global = true)]
    pub account: Option<u32>,
    /// Database file (required: clap cannot require a global flag, so the command checks it and exits 2); a scan
    /// never creates it (`auth login` does).
    #[arg(long, global = true)]
    pub db: Option<PathBuf>,
    /// Daily download limit in megabytes (1,000,000 bytes); the scan stops at 90 % of it.
    #[arg(
        long,
        global = true,
        value_name = "MB",
        default_value_t = DEFAULT_DAILY_LIMIT_MB,
        value_parser = clap::value_parser!(u64).range(1..=MAX_DAILY_LIMIT_MB)
    )]
    pub daily_limit_mb: u64,
    /// Test only: point the engine at a fake Gmail described by this file.
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    pub fake_gmail: Option<PathBuf>,
    /// Simultaneous IMAP connections (1..=10; Gmail allows 15 per account).
    #[arg(
        long,
        value_name = "N",
        default_value_t = whosmailing_engine::DEFAULT_CONNECTIONS,
        value_parser = clap::value_parser!(u8).range(
            i64::from(whosmailing_engine::MIN_CONNECTIONS)..=i64::from(whosmailing_engine::MAX_CONNECTIONS)
        )
    )]
    pub connections: u8,
    /// Discard the stored scan of the mailbox and start from zero (without it a scan resumes).
    #[arg(long)]
    pub restart: bool,
    /// When the run is a sync, also check the whole message list against Gmail's even if the counts agree.
    #[arg(long)]
    pub verify: bool,
    /// Do not print progress lines on stderr.
    #[arg(long)]
    pub no_progress: bool,
    /// Test only: shuffle seed of the chunk order.
    #[arg(long, hide = true, value_name = "N", value_parser = parse_seed)]
    pub seed: Option<u64>,
    /// Test only: target messages per chunk.
    #[arg(
        long,
        hide = true,
        value_name = "N",
        value_parser = clap::value_parser!(u32).range(
            i64::from(whosmailing_engine::MIN_CHUNK_MESSAGES)..=i64::from(whosmailing_engine::MAX_CHUNK_MESSAGES)
        )
    )]
    pub chunk: Option<u32>,
}

/// `sync` flags (spec 05 section 10): the flags of `scan` that make sense for a sync, no `--restart`, no
/// sub-command.
#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Account address.
    #[arg(long, conflicts_with = "account")]
    pub email: Option<String>,
    /// Account id, as printed by `auth status`.
    #[arg(long)]
    pub account: Option<u32>,
    /// Database file (required: clap cannot require a global flag, so the command checks it and exits 2); a sync
    /// never creates it.
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// Daily download limit in megabytes (1,000,000 bytes); the sync stops at 90 % of it.
    #[arg(
        long,
        value_name = "MB",
        default_value_t = DEFAULT_DAILY_LIMIT_MB,
        value_parser = clap::value_parser!(u64).range(1..=MAX_DAILY_LIMIT_MB)
    )]
    pub daily_limit_mb: u64,
    /// Test only: point the engine at a fake Gmail described by this file.
    #[arg(long, hide = true, value_name = "FILE")]
    pub fake_gmail: Option<PathBuf>,
    /// Simultaneous IMAP connections for the new mail (1..=10; the other stages use one).
    #[arg(
        long,
        value_name = "N",
        default_value_t = whosmailing_engine::DEFAULT_CONNECTIONS,
        value_parser = clap::value_parser!(u8).range(
            i64::from(whosmailing_engine::MIN_CONNECTIONS)..=i64::from(whosmailing_engine::MAX_CONNECTIONS)
        )
    )]
    pub connections: u8,
    /// Check the whole message list against Gmail's even if the counts agree (finds deletions the counts hide).
    #[arg(long)]
    pub verify: bool,
    /// Do not print progress lines on stderr.
    #[arg(long)]
    pub no_progress: bool,
    /// Test only: shuffle seed of the chunk order.
    #[arg(long, hide = true, value_name = "N", value_parser = parse_seed)]
    pub seed: Option<u64>,
    /// Test only: target messages per chunk.
    #[arg(
        long,
        hide = true,
        value_name = "N",
        value_parser = clap::value_parser!(u32).range(
            i64::from(whosmailing_engine::MIN_CHUNK_MESSAGES)..=i64::from(whosmailing_engine::MAX_CHUNK_MESSAGES)
        )
    )]
    pub chunk: Option<u32>,
}

/// `attachments` flags (spec 06 section 11). `--db`, the account selector and the hidden `--fake-gmail` are global
/// to `attachments` and `attachments status`; the others belong to the run.
#[derive(Debug, Args)]
pub struct AttachmentsArgs {
    /// `status`: what the database says about the attachment data (local, no network, no lock).
    #[command(subcommand)]
    pub cmd: Option<AttachmentsCommand>,
    /// Account address.
    #[arg(long, global = true, conflicts_with = "account")]
    pub email: Option<String>,
    /// Account id, as printed by `auth status`.
    #[arg(long, global = true)]
    pub account: Option<u32>,
    /// Database file (required: clap cannot require a global flag, so the command checks it and exits 2); the pass
    /// never creates it (`auth login` does).
    #[arg(long, global = true)]
    pub db: Option<PathBuf>,
    /// Test only: point the engine at a fake Gmail described by this file.
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    pub fake_gmail: Option<PathBuf>,
    /// Daily download limit in megabytes (1,000,000 bytes); the pass stops at 90 % of it.
    #[arg(
        long,
        value_name = "MB",
        default_value_t = DEFAULT_DAILY_LIMIT_MB,
        value_parser = clap::value_parser!(u64).range(1..=MAX_DAILY_LIMIT_MB)
    )]
    pub daily_limit_mb: u64,
    /// Simultaneous IMAP connections (1..=10; Gmail allows 15 per account).
    #[arg(
        long,
        value_name = "N",
        default_value_t = whosmailing_engine::DEFAULT_CONNECTIONS,
        value_parser = clap::value_parser!(u8).range(
            i64::from(whosmailing_engine::MIN_CONNECTIONS)..=i64::from(whosmailing_engine::MAX_CONNECTIONS)
        )
    )]
    pub connections: u8,
    /// Forget every stored attachment result first, then read the structure of every message again.
    #[arg(long)]
    pub rescan: bool,
    /// Do not print progress lines on stderr.
    #[arg(long)]
    pub no_progress: bool,
    /// Test only: shuffle seed of the window order.
    #[arg(long, hide = true, value_name = "N", value_parser = parse_seed)]
    pub seed: Option<u64>,
    /// Test only: messages per window.
    #[arg(
        long,
        hide = true,
        value_name = "N",
        value_parser = clap::value_parser!(u32).range(
            i64::from(whosmailing_engine::MIN_ATTACH_WINDOW_ROWS)..=i64::from(whosmailing_engine::MAX_ATTACH_WINDOW_ROWS)
        )
    )]
    pub window: Option<u32>,
}

/// `attachments` sub-commands.
#[derive(Clone, Copy, Debug, Subcommand)]
pub enum AttachmentsCommand {
    /// Messages scanned and not, messages with attachments, the split by kind and the date of the last complete
    /// pass, from the database alone.
    Status,
}

/// Largest `trash plan --max` (spec 07 D7): the engine's batch cap.
pub const MAX_PLAN_MESSAGES: u32 = whosmailing_engine::MAX_BATCH_MESSAGES;

/// `trash` flags (spec 07 section 10). `--db`, the account selector and the hidden `--fake-gmail` are global to
/// the four sub-commands.
#[derive(Debug, Args)]
pub struct TrashArgs {
    /// What to do.
    #[command(subcommand)]
    pub cmd: TrashMoveCommand,
    /// Account address.
    #[arg(long, global = true, conflicts_with = "account")]
    pub email: Option<String>,
    /// Account id, as printed by `auth status`.
    #[arg(long, global = true)]
    pub account: Option<u32>,
    /// Database file (required: clap cannot require a global flag, so the command checks it and exits 2); the
    /// Trash move never creates it and never takes demo data.
    #[arg(long, global = true)]
    pub db: Option<PathBuf>,
    /// Test only: point the engine at a fake Gmail described by this file.
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    pub fake_gmail: Option<PathBuf>,
}

/// `trash` sub-commands.
#[derive(Debug, Subcommand)]
pub enum TrashMoveCommand {
    /// Freeze the messages of one node of the drill-down into a draft batch (local: no network, no keyring).
    Plan(TrashPlanArgs),
    /// Verify a draft against Gmail read-only (a dry run), or with `--confirm CODE` move it to Gmail's Trash.
    Apply(TrashApplyArgs),
    /// The batches of the account with their counts (local).
    Status(TrashStatusArgs),
    /// Turn a draft that was never confirmed into an aborted batch (local).
    Discard(TrashDiscardArgs),
}

/// `trash plan` flags: the query flags of `detail` and the node to freeze.
#[derive(Debug, Args)]
pub struct TrashPlanArgs {
    /// Query flags (the level the node belongs to; `--search` is ignored: the node is named by `--node`).
    #[command(flatten)]
    pub query: QueryFlags,
    /// The node to freeze, `<axis>=<label>`; the axis must be the current level's axis.
    #[arg(long, value_name = "AXIS=LABEL", value_parser = parse_label_step)]
    pub node: LabelStep,
    /// Most messages in the batch (a plan above it is refused, never cut).
    #[arg(
        long,
        value_name = "N",
        default_value_t = MAX_PLAN_MESSAGES,
        value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_PLAN_MESSAGES))
    )]
    pub max: u32,
    /// Keep starred messages in the plan (the default leaves them out; the desktop app has no such switch).
    #[arg(long)]
    pub include_starred: bool,
}

/// `trash apply` flags (spec 07 D5, D6, D14).
#[derive(Debug, Args)]
pub struct TrashApplyArgs {
    /// The draft batch printed by `trash plan`.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(i64).range(1..))]
    pub batch: i64,
    /// The confirm code of the plan (12 lower-case hexadecimal characters). Without it the command is a dry run:
    /// it verifies and writes nothing.
    #[arg(long, value_name = "CODE", value_parser = parse_confirm_code)]
    pub confirm: Option<String>,
    /// Acknowledge that `--confirm` moves mail in your real Gmail account (required against Google's servers).
    #[arg(long, requires = "confirm")]
    pub real_account: bool,
    /// Do not print progress lines on stderr.
    #[arg(long)]
    pub no_progress: bool,
    /// Test only: accepted so that the test harness can pass the same flags as for `scan`; the Trash move has no
    /// shuffled order, so it changes nothing.
    #[arg(long, hide = true, value_name = "N", value_parser = parse_seed)]
    pub seed: Option<u64>,
    /// Test only: UIDs per `UID MOVE` and per verification fetch.
    #[arg(
        long,
        hide = true,
        value_name = "N",
        value_parser = clap::value_parser!(u32).range(1..=500)
    )]
    pub chunk: Option<u32>,
}

/// `trash status` flags.
#[derive(Debug, Args)]
pub struct TrashStatusArgs {
    /// Show one batch only.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(i64).range(1..))]
    pub batch: Option<i64>,
}

/// `trash discard` flags.
#[derive(Debug, Args)]
pub struct TrashDiscardArgs {
    /// The draft batch to discard.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(i64).range(1..))]
    pub batch: i64,
}

/// Parses a confirm code: twelve lower-case hexadecimal characters (spec 07 section 7.3).
pub fn parse_confirm_code(s: &str) -> Result<String, String> {
    if whosmailing_bridge::trash::is_confirm_code(s) {
        Ok(s.to_owned())
    } else {
        Err("a confirm code is 12 lower-case hexadecimal characters".to_owned())
    }
}

/// `scan` sub-commands.
#[derive(Clone, Copy, Debug, Subcommand)]
pub enum ScanCommand {
    /// Messages saved, chunks pending or failed, and today's download, from the database alone.
    Status,
}

/// Parses a seed in decimal or `0x`-prefixed hexadecimal (underscores allowed).
pub fn parse_seed(s: &str) -> Result<u64, String> {
    let t = s.trim().replace('_', "");
    let parsed = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => t.parse::<u64>(),
    };
    parsed.map_err(|e| format!("invalid seed `{s}`: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn sync_takes_verify_and_no_restart() {
        let cli = Cli::try_parse_from(["whosmailing", "sync", "--db", "x.db", "--verify"]).unwrap();
        let Command::Sync(a) = cli.command else {
            panic!("not a sync command");
        };
        assert!(a.verify);
        assert!(Cli::try_parse_from(["whosmailing", "sync", "--db", "x.db", "--restart"]).is_err());
        assert!(Cli::try_parse_from(["whosmailing", "sync", "status"]).is_err());
        let cli = Cli::try_parse_from(["whosmailing", "scan", "--db", "x.db", "--verify"]).unwrap();
        let Command::Scan(a) = cli.command else {
            panic!("not a scan command");
        };
        assert!(a.verify);
    }

    #[test]
    fn attachments_takes_its_flags_and_a_status_subcommand() {
        let cli = Cli::try_parse_from([
            "whosmailing",
            "attachments",
            "--db",
            "dir with space/x.db",
            "--connections",
            "3",
            "--rescan",
            "--no-progress",
            "--window",
            "50",
        ])
        .unwrap();
        let Command::Attachments(a) = cli.command else {
            panic!("not an attachments command");
        };
        assert!(a.cmd.is_none() && a.rescan && a.no_progress);
        assert_eq!((a.connections, a.window), (3, Some(50)));
        assert_eq!(a.daily_limit_mb, DEFAULT_DAILY_LIMIT_MB);

        let cli =
            Cli::try_parse_from(["whosmailing", "attachments", "status", "--db", "x.db"]).unwrap();
        let Command::Attachments(a) = cli.command else {
            panic!("not an attachments command");
        };
        assert!(matches!(a.cmd, Some(AttachmentsCommand::Status)));
        assert_eq!(a.db.as_deref(), Some(std::path::Path::new("x.db")));
    }

    #[test]
    fn attachments_refuses_what_it_has_no_use_for() {
        for bad in [
            ["whosmailing", "attachments", "--restart"].as_slice(),
            ["whosmailing", "attachments", "--verify"].as_slice(),
            ["whosmailing", "attachments", "--connections", "0"].as_slice(),
            ["whosmailing", "attachments", "--connections", "11"].as_slice(),
            ["whosmailing", "attachments", "--window", "49"].as_slice(),
            [
                "whosmailing",
                "attachments",
                "--email",
                "a@b.c",
                "--account",
                "1",
            ]
            .as_slice(),
            ["whosmailing", "attachments", "status", "--rescan"].as_slice(),
        ] {
            assert!(Cli::try_parse_from(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn clap_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn seed_forms() {
        assert_eq!(parse_seed("42"), Ok(42));
        assert_eq!(parse_seed("0x4D41_494C_5343_414E"), Ok(DEFAULT_SEED));
        assert!(parse_seed("zz").is_err());
    }

    #[test]
    fn query_defaults() {
        let cli = Cli::try_parse_from(["whosmailing", "query", "--demo", "10"]).unwrap();
        let Command::Query(q) = cli.command else {
            panic!("not a query")
        };
        assert_eq!(
            q.query.group_by,
            vec![Axis::Domain, Axis::Sender, Axis::Message]
        );
        assert_eq!(q.query.limit, 50);
        assert!(!q.query.asc);
        assert!(!cli.json);
    }

    #[test]
    fn source_is_required_and_exclusive() {
        assert!(Cli::try_parse_from(["whosmailing", "query"]).is_err());
        assert!(
            Cli::try_parse_from(["whosmailing", "query", "--db", "a.db", "--demo", "5"]).is_err()
        );
    }

    #[test]
    fn limit_range_enforced() {
        assert!(
            Cli::try_parse_from(["whosmailing", "query", "--demo", "5", "--limit", "0"]).is_err()
        );
        assert!(
            Cli::try_parse_from(["whosmailing", "query", "--demo", "5", "--limit", "501"]).is_err()
        );
    }

    #[test]
    fn count_and_demo_are_capped() {
        let max = MAX_COUNT.to_string();
        let over = (u64::from(MAX_COUNT) + 1).to_string();
        for cmd in [
            &["query", "--demo"][..],
            &["detail", "--node", "domain=x", "--demo"],
            &["demo", "generate", "--db", "x.db", "--count"],
            &["bench", "--count"],
        ] {
            let mut ok = vec!["whosmailing"];
            ok.extend_from_slice(cmd);
            ok.push(&max);
            assert!(Cli::try_parse_from(&ok).is_ok(), "{cmd:?} {max}");
            for bad in [over.as_str(), "4294967295", "4294967296", "0"] {
                let mut v = vec!["whosmailing"];
                v.extend_from_slice(cmd);
                v.push(bad);
                assert!(Cli::try_parse_from(&v).is_err(), "{cmd:?} {bad}");
            }
        }
    }

    #[test]
    fn login_timeout_range_matches_the_engine() {
        use whosmailing_engine::LoginOptions;
        assert_eq!(MIN_LOGIN_TIMEOUT_SECS, LoginOptions::MIN_TIMEOUT.as_secs());
        assert_eq!(MAX_LOGIN_TIMEOUT_SECS, LoginOptions::MAX_TIMEOUT.as_secs());
        assert_eq!(
            DEFAULT_LOGIN_TIMEOUT_SECS,
            LoginOptions::default().timeout.as_secs()
        );
        let base = [
            "whosmailing",
            "auth",
            "login",
            "--email",
            "a@gmail.com",
            "--timeout",
        ];
        for ok in ["30", "300", "900"] {
            let mut v = base.to_vec();
            v.push(ok);
            assert!(Cli::try_parse_from(&v).is_ok(), "{ok}");
        }
        for bad in ["0", "29", "901", "-1", "x"] {
            let mut v = base.to_vec();
            v.push(bad);
            assert!(Cli::try_parse_from(&v).is_err(), "{bad}");
        }
    }

    #[test]
    fn email_and_account_exclude_each_other() {
        assert!(
            Cli::try_parse_from([
                "whosmailing",
                "imap",
                "folders",
                "--email",
                "a@b.c",
                "--account",
                "1"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["whosmailing", "imap", "folders", "--account", "1"]).is_ok());
        assert!(Cli::try_parse_from(["whosmailing", "imap", "folders"]).is_ok());
    }

    #[test]
    fn examine_needs_exactly_one_target() {
        assert!(Cli::try_parse_from(["whosmailing", "imap", "examine"]).is_err());
        assert!(Cli::try_parse_from(["whosmailing", "imap", "examine", "INBOX"]).is_ok());
        assert!(
            Cli::try_parse_from(["whosmailing", "imap", "examine", "--special-use", "all"]).is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "whosmailing",
                "imap",
                "examine",
                "INBOX",
                "--special-use",
                "all"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from(["whosmailing", "imap", "examine", "--special-use", "spam"])
                .is_err()
        );
    }

    #[test]
    fn the_fake_flag_is_hidden_from_help() {
        let mut cmd = Cli::command();
        let login = cmd
            .find_subcommand_mut("auth")
            .and_then(|a| a.find_subcommand_mut("login"))
            .map(|l| l.render_long_help().to_string())
            .unwrap_or_default();
        assert!(login.contains("--timeout"), "{login}");
        assert!(!login.contains("fake-gmail"), "{login}");
    }

    #[test]
    fn json_is_global() {
        let cli = Cli::try_parse_from(["whosmailing", "info", "--db", "x.db", "--json"]).unwrap();
        assert!(cli.json);
    }

    #[test]
    fn header_value_may_start_with_hyphen() {
        let cli = Cli::try_parse_from([
            "whosmailing",
            "headers",
            "parse",
            "--field",
            "from",
            "--value",
            "-x@y.z",
        ])
        .unwrap();
        let Command::Headers {
            cmd: HeadersCommand::Parse(p),
        } = cli.command
        else {
            panic!("not headers parse")
        };
        assert_eq!(p.value, "-x@y.z");
    }
}
