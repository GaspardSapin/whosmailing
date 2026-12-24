//! The write path of step 7 (spec `docs/specs/07-trash.md` sections 5 and 6): `TrashMoveSession`, the closed
//! grammar of its two write lines, the armed scope and the authorization of a move.
//!
//! This is the only module of the crate (with `wire.rs`) that may name `Policy::TrashMove`. Wave 1 of stream S1
//! (pure, fixture-tested): `TrashMoveCommand` (the closed grammar), `TrashMoveScope` (the armed names),
//! `MoveAuthorization`, and the bounded readers of the `SELECT` and `UID MOVE` answers. The session methods are
//! still phase-0 stubs (wave 2).

use std::time::Duration;

mod authorization;
mod command;
pub(crate) mod harness;
mod response;
mod scope;
mod session;

pub use authorization::{AuthorizationError, MAX_AUTHORIZED_UIDS, MoveAuthorization};
pub use response::{CopyUid, MoveOutcome, SelectedAll};
pub use scope::TrashTargets;
pub use session::TrashMoveSession;

pub(crate) use command::TrashMoveCommand;
pub(crate) use response::{move_timeouts, read_move, read_select};
pub(crate) use scope::{ScopeCell, TrashMoveScope};

/// Most `EXPUNGE` lines the reader accepts in the answer of one `UID MOVE` (spec 07 I38, section 6.4).
pub const MAX_EXPUNGE_LINES: usize = 1_000;
/// Total time budget of one `UID MOVE` (spec 07 section 6.4; 60 s of silence is the other bound).
pub const MOVE_TIMEOUT: Duration = Duration::from_secs(120);
