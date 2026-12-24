//! IMAP download counters per account and day, and quota snapshots.

use rusqlite::{OptionalExtension, TransactionBehavior};

use crate::{Store, StoreError, harden};

fn too_large(what: &str, v: u64) -> StoreError {
    StoreError::InvalidInput(format!("{what} {v} exceeds i64::MAX"))
}

impl Store {
    /// Adds `bytes` downloaded on UTC day `day` to `account_id`'s counter
    /// (saturating at `i64::MAX`).
    ///
    /// # Errors
    /// `InvalidInput` (`bytes > i64::MAX`), `Corrupt` (negative stored value), `Sqlite`.
    pub fn add_imap_bytes(
        &mut self,
        account_id: u32,
        day: u32,
        bytes: u64,
    ) -> Result<(), StoreError> {
        let add = i64::try_from(bytes).map_err(|_| too_large("bytes", bytes))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old: Option<i64> = tx
            .prepare_cached("SELECT bytes_down FROM imap_usage WHERE account_id = ?1 AND day = ?2")?
            .query_row((account_id, day), |r| r.get(0))
            .optional()?;
        let old = old.unwrap_or(0);
        if old < 0 {
            return Err(StoreError::Corrupt(format!(
                "imap_usage: negative value {old}"
            )));
        }
        // Summed in Rust: SQLite turns an overflowing integer sum into a REAL.
        tx.prepare_cached(
            "INSERT INTO imap_usage (account_id, day, bytes_down) VALUES (?1, ?2, ?3) \
             ON CONFLICT (account_id, day) DO UPDATE SET bytes_down = excluded.bytes_down",
        )?
        .execute((account_id, day, old.saturating_add(add)))?;
        tx.commit()?;
        Ok(())
    }

    /// Bytes downloaded by `account_id` on UTC day `day` (0 when none).
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `Corrupt` (negative stored value), `Sqlite`, `Timeout` when the time budget
    /// expires.
    pub fn imap_bytes(&self, account_id: u32, day: u32) -> Result<u64, StoreError> {
        let (_armed, _) = self.read_guard("the IMAP usage counter")?;
        self.imap_bytes_inner(account_id, day)
            .map_err(harden::hostile)
    }

    fn imap_bytes_inner(&self, account_id: u32, day: u32) -> Result<u64, StoreError> {
        let v: Option<i64> = self
            .conn
            .prepare_cached("SELECT bytes_down FROM imap_usage WHERE account_id = ?1 AND day = ?2")?
            .query_row((account_id, day), |r| r.get(0))
            .optional()?;
        let v = v.unwrap_or(0);
        u64::try_from(v).map_err(|_| StoreError::Corrupt(format!("imap_usage: negative value {v}")))
    }

    /// Records the account's quota (`GETQUOTAROOT`, KiB) checked at unix second `at`.
    ///
    /// # Errors
    /// `NotFound` (unknown account), `InvalidInput` (value > `i64::MAX`), `Sqlite`.
    pub fn set_quota(
        &mut self,
        account_id: u32,
        used_kb: u64,
        limit_kb: u64,
        at: i64,
    ) -> Result<(), StoreError> {
        let used = i64::try_from(used_kb).map_err(|_| too_large("used_kb", used_kb))?;
        let limit = i64::try_from(limit_kb).map_err(|_| too_large("limit_kb", limit_kb))?;
        let n = self
            .conn
            .prepare_cached(
                "UPDATE accounts SET quota_used_kb = ?1, quota_limit_kb = ?2, quota_checked_at = ?3 \
                 WHERE id = ?4",
            )?
            .execute((used, limit, at, account_id))?;
        if n == 0 {
            return Err(StoreError::NotFound(format!("account {account_id}")));
        }
        Ok(())
    }

    /// Last recorded quota of `account_id` as `(used_kb, limit_kb, checked_at)`;
    /// `None` when never recorded.
    ///
    /// Runs under the time budget (F6).
    ///
    /// # Errors
    /// `NotFound` (unknown account), `Corrupt` (negative value), `Sqlite`,
    /// `Timeout` when the time budget expires.
    pub fn quota(&self, account_id: u32) -> Result<Option<(u64, u64, i64)>, StoreError> {
        let (_armed, _) = self.read_guard("the account quota")?;
        self.quota_inner(account_id).map_err(harden::hostile)
    }

    fn quota_inner(&self, account_id: u32) -> Result<Option<(u64, u64, i64)>, StoreError> {
        type Row = (Option<i64>, Option<i64>, Option<i64>);
        let row: Option<Row> = self
            .conn
            .prepare_cached(
                "SELECT quota_used_kb, quota_limit_kb, quota_checked_at FROM accounts WHERE id = ?1",
            )?
            .query_row([account_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some(row) = row else {
            return Err(StoreError::NotFound(format!("account {account_id}")));
        };
        let (Some(used), Some(limit), Some(at)) = row else {
            return Ok(None);
        };
        let conv = |v: i64| {
            u64::try_from(v).map_err(|_| StoreError::Corrupt(format!("accounts quota: {v}")))
        };
        Ok(Some((conv(used)?, conv(limit)?, at)))
    }
}
