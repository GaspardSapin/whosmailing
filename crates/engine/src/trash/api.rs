//! `Engine::trash_plan` and `Engine::trash_batches` (spec 07 section 8.1): the two local calls. Neither
//! opens a connection, reads a token or touches the keyring (invariant I37).

use whosmailing_bridge::session::MAX_SEARCH_CHARS;
use whosmailing_bridge::trash::{RULE_RECORD_VERSION, TYPED_COUNT_ABOVE, trash_label};
use whosmailing_bridge::{
    Axis, TrashBatchState, TrashBatchView, TrashExclusions, TrashPlan, TrashPlanRequest,
    TrashRuleRecord, TrashSample,
};
use whosmailing_model as m;
use whosmailing_store::{
    BatchState, DRAFT_LIFETIME_SECS, DbLock, DigestRecord, DigestSample, Store, StoreError,
    TrashMoveItem, confirm_code, digest_batch, digest_to_hex,
};

use super::decide::{PlanDecideInput, PlanDecision, decide_plan};
use super::plan::{SampleRow, freeze};
use super::problem::TrashProblem;
use super::{PlanOptions, SECS_PER_DAY};
use crate::accounts::AccountRef;
use crate::error::EngineError;
use crate::live_model::Fingerprint;
use crate::scan::{ModelSource, find_mailbox};
use crate::{Engine, Shared, blocking};

impl Engine {
    /// Freezes the rows of the node the user selected into a `Draft` batch (spec 07 D1, D7, D10): the rows are
    /// selected once under one read lock, protected mail is left out and counted, the list is written with its
    /// digest in one transaction, and the confirm code is returned. Local only: no connection is made. Takes `<db>.lock` without waiting (P5): `DatabaseBusy` (`busy`) when another run holds it.
    ///
    /// The rows of a node ignore `query.search`, so the engine clears it before selecting: the plan, the label and
    /// the digest cannot depend on it (S7-3).
    ///
    /// Errors: `BadRequest` (a search over 256 characters, before the model is read),
    /// `Trash(Busy | DemoDatabase | NoCompleteScan | PlanEmpty | PlanTooLarge)`, `Query(..)` (a bad node),
    /// `AccountNotFound`, `InvalidEmail`, `Store(..)`.
    pub async fn trash_plan(
        &self,
        account: AccountRef,
        req: TrashPlanRequest,
        opts: PlanOptions,
    ) -> Result<TrashPlan, EngineError> {
        // The same rule and the same constant as the bridge's `check_query` (S7-3), before any other work.
        if req
            .query
            .search
            .as_ref()
            .is_some_and(|s| s.chars().nth(MAX_SEARCH_CHARS).is_some())
        {
            return Err(EngineError::BadRequest(
                "search is longer than 256 characters",
            ));
        }
        let resolved = self.shared.resolve_account(account).await?;
        if req.account_id != resolved.id {
            return Err(EngineError::AccountNotFound);
        }
        let busy = self
            .shared
            .scans
            .current()
            .is_some_and(|r| r.progress.is_running());
        let shared = std::sync::Arc::clone(&self.shared);
        blocking(move || plan_blocking(&shared, resolved.id, &req, &opts, busy)).await
    }

    /// The account's batches, newest first, at most 50, with their counts. Local and read-only.
    ///
    /// Errors: `AccountNotFound`, `InvalidEmail`, `Store(..)` (a stored `rule_json` that does not parse is
    /// `Corrupt`).
    pub async fn trash_batches(
        &self,
        account: AccountRef,
    ) -> Result<Vec<TrashBatchView>, EngineError> {
        let resolved = self.shared.resolve_account(account).await?;
        let path = self.shared.config.db_path.clone();
        blocking(move || {
            let store = match Store::open_read_only(&path) {
                Ok(store) => store,
                Err(StoreError::NotFound(_)) => return Err(EngineError::AccountNotFound),
                Err(e) => return Err(e.into()),
            };
            let mut out = Vec::new();
            for row in
                store.list_trash_move_batches(resolved.id, whosmailing_store::MAX_LISTED_BATCHES)?
            {
                let record = TrashRuleRecord::from_json(&row.rule_json).map_err(|_| {
                    EngineError::Store(StoreError::Corrupt(
                        "a trash move rule record is not valid".into(),
                    ))
                })?;
                out.push(TrashBatchView {
                    id: row.id,
                    state: batch_state(row.state),
                    label: record.label,
                    count: record.count,
                    bytes: record.bytes,
                    created_at: row.created_at,
                    confirmed_at: row.confirmed_at,
                    moved: row.counts.moved.count,
                    gone: row.counts.gone.count,
                    protected: row.counts.protected.count,
                    failed: row.counts.failed.count,
                    // The engine has no window; the shell overwrites this on a platform where it was never seen.
                    native_confirm: true,
                });
            }
            Ok(out)
        })
        .await
    }
}

/// The wire state of a stored batch.
fn batch_state(state: BatchState) -> TrashBatchState {
    match state {
        BatchState::Draft => TrashBatchState::Draft,
        BatchState::Confirmed => TrashBatchState::Confirmed,
        BatchState::Running => TrashBatchState::Running,
        BatchState::Done => TrashBatchState::Done,
        // `BatchState` is exhaustive today; an unknown state reads as aborted (never as running).
        _ => TrashBatchState::Aborted,
    }
}

/// Wire query to model query (the bridge keeps its own conversion private).
fn model_query(q: &whosmailing_bridge::Query) -> m::Query {
    use whosmailing_bridge as b;
    m::Query {
        surface: match q.surface {
            b::Surface::Size => m::Surface::Size,
            b::Surface::Count => m::Surface::Count,
        },
        box_filter: match q.box_filter {
            b::BoxFilter::All => m::BoxFilter::All,
            b::BoxFilter::Received => m::BoxFilter::Received,
            b::BoxFilter::Sent => m::BoxFilter::Sent,
        },
        read: match q.read {
            b::ReadFilter::All => m::ReadFilter::All,
            b::ReadFilter::Unread => m::ReadFilter::Unread,
            b::ReadFilter::Read => m::ReadFilter::Read,
        },
        sources: q.sources.clone(),
        group_by: q.group_by.iter().map(|&a| a.into()).collect(),
        path: q.path.iter().map(|&p| p.into()).collect(),
        search: q.search.clone(),
        limit: q.limit,
        sort: match q.sort {
            b::SortKey::Surface => m::SortKey::Surface,
            b::SortKey::Count => m::SortKey::Count,
            b::SortKey::Bytes => m::SortKey::Bytes,
            b::SortKey::LastDate => m::SortKey::LastDate,
            b::SortKey::Label => m::SortKey::Label,
        },
        descending: q.descending,
        generation: q.generation,
    }
}

/// `true` when the host of `address` is a look-alike (the sample shows the ASCII form then).
pub(super) fn party_is_suspicious(address: &str) -> bool {
    address
        .rsplit_once('@')
        .is_some_and(|(_, host)| whosmailing_headers::is_suspicious_host(host))
}

/// The fixed code of an axis in the digest (spec 07 section 7.3: `axis u8`).
fn axis_code(axis: Axis) -> u8 {
    match axis {
        Axis::Domain => 0,
        Axis::Sender => 1,
        Axis::Message => 2,
        Axis::Year => 3,
        Axis::Label => 4,
        Axis::Subdomain => 5,
    }
}

/// The fields of `record` the digest covers (every field but the digest itself, spec 07 section 7.3).
pub(super) fn digest_record(record: &TrashRuleRecord) -> DigestRecord {
    DigestRecord {
        account_id: record.account_id,
        mailbox: record.mailbox,
        uidvalidity: record.uidvalidity,
        count: record.count,
        bytes: record.bytes,
        first_day: record.first_day,
        last_day: record.last_day,
        last_sync_at: record.last_sync_at,
        axis: axis_code(record.axis),
        protect_starred: record.protect_starred,
        protect_drafts: record.protect_drafts,
        starred: record.exclusions.starred,
        drafts: record.exclusions.drafts,
        sent: record.exclusions.sent,
        label: record.label.clone(),
        sample: record
            .sample
            .iter()
            .map(|row| DigestSample {
                size: row.size,
                day: row.day,
                suspicious: row.party_is_suspicious,
                party: row.party.clone(),
            })
            .collect(),
    }
}

/// One sample row of the wire.
pub(super) fn wire_sample(size: u32, day: u32, party: &str) -> TrashSample {
    TrashSample::new(u64::from(size), day, party, party_is_suspicious(party))
}

fn wire_samples(rows: &[SampleRow]) -> Vec<TrashSample> {
    rows.iter()
        .map(|r| wire_sample(r.size, r.day, &r.party))
        .collect()
}

/// The body of `trash_plan`, on a blocking thread.
fn plan_blocking(
    shared: &Shared,
    account: u32,
    req: &TrashPlanRequest,
    opts: &PlanOptions,
    run_active: bool,
) -> Result<TrashPlan, EngineError> {
    let path = shared.config.db_path.clone();
    // P5: `<db>.lock`, never waited for. A plan from another process could otherwise supersede (cancel) the Draft
    // a run there is confirming; with the lock it is `busy`, as the in-process `scanBusy` already is. Held until the
    // Draft is written.
    // A run of this process holds the lock itself: it is `scanBusy` (decide_plan), not `busy`.
    if run_active {
        return Err(TrashProblem::Busy.into());
    }
    let _lock = DbLock::acquire(&path).map_err(crate::scan::lock_error)?;
    let mut store = match Store::open_existing(&path) {
        Ok(store) => store,
        Err(StoreError::NotFound(_)) => return Err(EngineError::AccountNotFound),
        Err(e) => return Err(e.into()),
    };
    let demo = store.meta("demo_seed")?.is_some();
    let mailbox = find_mailbox(&store, account)?;
    let state = mailbox.map(|id| store.mailbox_state(id)).transpose()?;
    // The refusals that need no model come first (a zero or one-message selection stands for "anything").
    if let PlanDecision::Refuse(problem) = decide_plan(&PlanDecideInput {
        run_active,
        demo,
        all_mail: state.as_ref(),
        eligible: 1,
        max_messages: opts.max_messages,
    }) {
        return Err(problem.into());
    }
    let (Some(mailbox), Some(state)) = (mailbox, state) else {
        return Err(TrashProblem::NoCompleteScan.into());
    };

    // The model: the live one when the database is what the last run left, else a load.
    let source = match shared
        .live_models
        .is_cached()
        .then(|| Fingerprint::read(&store))
        .transpose()?
        .and_then(|fingerprint| shared.live_models.reuse(&fingerprint))
    {
        Some(model) => ModelSource::Reused(model),
        None => ModelSource::Loaded(Box::new(store.load_model()?)),
    };
    let mut query = model_query(&req.query);
    query.search = None;
    let node: m::PathStep = req.node.into();
    let box_is_sent = query.box_filter == m::BoxFilter::Sent;
    let (label, frozen) = source.read(|model| {
        let rows = model.select_rows(&query, Some(node))?;
        let label = model.node_detail(&query, node)?.node.label;
        let frozen = freeze(model, &rows, mailbox, opts, box_is_sent)?;
        Ok::<_, EngineError>((label, frozen))
    })??;

    if let PlanDecision::Refuse(problem) = decide_plan(&PlanDecideInput {
        run_active,
        demo,
        all_mail: Some(&state),
        eligible: frozen.eligible,
        max_messages: opts.max_messages,
    }) {
        return Err(problem.into());
    }
    let label = trash_label(&label);
    let mut record = TrashRuleRecord {
        v: RULE_RECORD_VERSION,
        label: label.clone(),
        axis: req.node.axis,
        account_id: account,
        mailbox,
        uidvalidity: state.uidvalidity,
        count: frozen.eligible,
        bytes: frozen.bytes,
        first_day: frozen.first_day,
        last_day: frozen.last_day,
        exclusions: TrashExclusions {
            starred: frozen.exclusions.starred,
            drafts: frozen.exclusions.drafts,
            sent: frozen.exclusions.sent,
        },
        protect_starred: frozen.exclusions.protect_starred,
        protect_drafts: true,
        sample: wire_samples(&frozen.sample),
        last_sync_at: state.last_sync_at.or(state.last_full_scan_at),
        digest: String::new(),
    };
    let digest = digest_batch(&digest_record(&record), &frozen.items);
    record.digest = digest_to_hex(&digest);
    let json = record
        .to_json()
        .map_err(|_| EngineError::Internal("the rule record could not be written"))?;
    let items: &[TrashMoveItem] = &frozen.items;
    let batch = store.create_trash_plan(account, &json, items)?;
    let (_, _, created_at, _) = store.trash_move_rule_json(batch)?;
    let now = (opts.now)();
    let stale_days = record
        .last_sync_at
        .map(|t| u32::try_from(now.saturating_sub(t).max(0) / SECS_PER_DAY).unwrap_or(u32::MAX));
    Ok(TrashPlan {
        batch_id: batch,
        label,
        count: frozen.eligible,
        bytes: frozen.bytes,
        first_day: frozen.first_day,
        last_day: frozen.last_day,
        exclusions: TrashExclusions {
            starred: frozen.exclusions.starred,
            drafts: frozen.exclusions.drafts,
            sent: frozen.exclusions.sent,
        },
        sample: record.sample.clone(),
        confirm_code: confirm_code(&digest),
        expires_at: created_at.saturating_add(DRAFT_LIFETIME_SECS),
        stale_days,
        needs_typed_count: frozen.eligible > TYPED_COUNT_ABOVE,
        // The platform is the shell's business (spec 08 D5): the engine has no window, so it says yes and the
        // desktop shell overwrites it on a platform where the native window was never seen.
        native_confirm: true,
    })
}
