//! The one file allowed to call a method that `clippy.toml` forbids (spec 03 section 6.3, layer 2).
//!
//! It holds exactly one call: `run_command_and_check_ok` with the constant [`ENABLE_CONDSTORE`]. No text from the
//! server, from a caller or from a format string ever reaches it, and the write guard checks the line again on
//! the wire. Step 7 adds `trash/` as the second and last allowed module.

use async_imap::Session;
use async_imap::error::Error;
use tokio::io::{AsyncRead, AsyncWrite};

/// The command of this file.
pub(crate) const ENABLE_CONDSTORE: &str = "ENABLE CONDSTORE";

/// Sends `ENABLE CONDSTORE` and waits for the tagged answer.
///
/// Errors: the `async-imap` error; a tagged `NO` is `Error::No` and the caller ignores it.
#[allow(clippy::disallowed_methods)]
pub(crate) async fn enable_condstore<T>(session: &mut Session<T>) -> Result<(), Error>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    session.run_command_and_check_ok(ENABLE_CONDSTORE).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::ReadOnlyCommand;

    #[test]
    fn the_constant_is_the_command_the_grammar_allows() {
        assert_eq!(
            ReadOnlyCommand::parse(ENABLE_CONDSTORE.as_bytes()),
            Ok(ReadOnlyCommand::EnableCondstore)
        );
    }
}
