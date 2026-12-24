//! What every Trash move suite needs: a signed-in fake with the write mode on and a complete scan, a plan of the
//! busiest domain, the options of a run, and the oracle that ends every test.

#![allow(dead_code)]

pub use crate::common::*;

use std::collections::BTreeSet;
use std::time::Duration;

use std::sync::Arc;
use whosmailing_bridge::{
    Axis, BoxFilter, PathStep, Query, ReadFilter, SortKey, Surface, TrashApplyRequest,
    TrashOutcome, TrashPlan, TrashPlanRequest, TrashSummary, TrashVerifyReport,
};

use whosmailing_engine::{
    AccountRef, ApplyOptions, EngineError, MoveConfirmer, ObservePolicy, PlanOptions, ScanHandle,
    ScanReport, ScriptedConfirmer, ThrottlePolicy,
};
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Locale, MessageLayout, Profile, Snapshot, TrashAllowed, TrashMoveMode,
};
use whosmailing_model as m;
use whosmailing_store::{ItemState, Store, TrashMoveCounts, TrashMoveItem};

/// A fake with `exists` messages among `uid_next - 1` UIDs and the given write mode.
pub fn config(exists: u32, uid_next: u32, seed: u64, mode: TrashMoveMode) -> FakeConfig {
    FakeConfig::default().trash_move(mode).account(
        FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(exists, uid_next).seed(seed)),
    )
}

/// A signed-in rig whose first scan is complete.
pub async fn base(exists: u32, uid_next: u32, seed: u64) -> Env {
    base_with(config(exists, uid_next, seed, TrashMoveMode::On)).await
}

/// [`base`] over any fake configuration.
pub async fn base_with(cfg: FakeConfig) -> Env {
    let env = scan_env_with(cfg, |_| {}).await;
    let report = scan(&env, opts()).await.expect("the first scan");
    assert!(report.summary.complete, "the base must be a complete scan");
    env
}

/// The query of the view and the node of the busiest domain.
pub fn busiest_domain(env: &Env) -> (Query, PathStep) {
    let model = reload(env);
    let level = model
        .query_level(&m::Query {
            group_by: vec![m::Axis::Domain, m::Axis::Sender],
            limit: 10,
            ..m::Query::default()
        })
        .expect("a level");
    let key = level.nodes.first().map_or(0, |n| n.key);
    (
        Query {
            surface: Surface::Size,
            box_filter: BoxFilter::All,
            read: ReadFilter::All,
            sources: vec![],
            group_by: vec![Axis::Domain, Axis::Sender],
            path: vec![],
            search: None,
            limit: 10,
            sort: SortKey::Surface,
            descending: true,
            generation: None,
        },
        PathStep {
            axis: Axis::Domain,
            key,
        },
    )
}

/// Plans the busiest domain.
pub async fn plan(env: &Env) -> Result<TrashPlan, EngineError> {
    let (query, node) = busiest_domain(env);
    env.engine
        .trash_plan(
            AccountRef::Id(1),
            TrashPlanRequest {
                account_id: 1,
                query,
                node,
            },
            PlanOptions::default(),
        )
        .await
}

/// A plan that must work, with enough messages to be a test.
pub async fn plan_ok(env: &Env) -> TrashPlan {
    let p = plan(env).await.expect("a plan");
    assert!(
        p.count >= 6,
        "the busiest domain holds {} messages",
        p.count
    );
    p
}

/// UIDs per `UID MOVE` in the tests: a plan of about 35 messages makes several slices.
pub const SLICE: u32 = 10;

/// The options of a run: small moves, millisecond waits.
pub fn apply_opts() -> ApplyOptions {
    let mut o = ApplyOptions {
        move_chunk: SLICE,
        ..ApplyOptions::default()
    };
    o.timeouts.reconnect_base = Duration::from_millis(5);
    // The observation rounds of a slice (spec 07 section 5.4) with millisecond waits, not 1, 3 and 6 s.
    o.observe = tight_rounds();
    o.throttle = ThrottlePolicy {
        base: Duration::from_millis(10),
        cap: Duration::from_millis(80),
        give_up_after: 8,
    };
    o
}

/// Observation rounds that wait 20 ms each.
pub fn tight_rounds() -> ObservePolicy {
    ObservePolicy {
        waits: [Duration::from_millis(20); 3],
    }
}

pub fn request(batch: i64, code: Option<&str>) -> TrashApplyRequest {
    TrashApplyRequest {
        account_id: 1,
        batch_id: batch,
        confirm_code: code.map(str::to_owned),
        language: whosmailing_bridge::UiLanguage::Fr,
    }
}

/// A confirmer that says yes to every question (the user clicked the button).
pub fn yes() -> Arc<ScriptedConfirmer> {
    Arc::new(ScriptedConfirmer::always_confirming())
}

/// Starts a run whose confirmer says yes.
pub async fn start(
    env: &Env,
    batch: i64,
    code: Option<&str>,
    opts: ApplyOptions,
) -> Result<ScanHandle, EngineError> {
    start_with(env, batch, code, opts, yes()).await
}

/// Starts a run with this confirmer.
pub async fn start_with(
    env: &Env,
    batch: i64,
    code: Option<&str>,
    opts: ApplyOptions,
    confirmer: Arc<dyn MoveConfirmer>,
) -> Result<ScanHandle, EngineError> {
    env.engine
        .trash_apply(AccountRef::Id(1), request(batch, code), opts, confirmer)
        .await
}

/// Runs to the end.
pub async fn apply(
    env: &Env,
    batch: i64,
    code: Option<&str>,
    opts: ApplyOptions,
) -> Result<ScanReport, EngineError> {
    start(env, batch, code, opts).await?.wait().await
}

/// The summary a move left in the report (panics for anything else).
pub fn summary(report: &ScanReport) -> TrashSummary {
    match &report.summary.trash {
        Some(TrashOutcome::Summary(s)) => *s,
        other => panic!("not a move summary: {other:?}"),
    }
}

/// The report a dry run left (panics for anything else).
pub fn verify_report(report: &ScanReport) -> TrashVerifyReport {
    match &report.summary.trash {
        Some(TrashOutcome::Verify(v)) => v.clone(),
        other => panic!("not a verify report: {other:?}"),
    }
}

pub fn store(env: &Env) -> Store {
    Store::open_read_only(&env.db).expect("open")
}

/// The items of a batch.
pub fn items(env: &Env, batch: i64) -> Vec<(TrashMoveItem, ItemState)> {
    store(env).trash_move_items(batch).expect("items")
}

pub fn uids_of(items: &[(TrashMoveItem, ItemState)]) -> Vec<u32> {
    items.iter().map(|(i, _)| i.uid).collect()
}

pub fn counts(env: &Env, batch: i64) -> TrashMoveCounts {
    store(env).trash_move_counts(batch).expect("counts")
}

/// UIDs of a batch in one state.
pub fn in_state(env: &Env, batch: i64, state: ItemState) -> BTreeSet<u32> {
    items(env, batch)
        .into_iter()
        .filter(|(_, s)| *s == state)
        .map(|(i, _)| i.uid)
        .collect()
}

/// The UIDs the fake moved so far, over all connections.
pub fn moved_uids(env: &Env) -> BTreeSet<u32> {
    env.fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.moved)
        .collect()
}

pub fn snapshot(env: &Env) -> Snapshot {
    env.fake.snapshot(EMAIL).expect("snapshot")
}

/// Ends a Trash move test: the fake's oracle over the whole log, then the engine rig.
pub async fn finish(env: Env, before: &Snapshot, confirmed: &[u32]) {
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    env.fake
        .assert_trash_moves_only(&TrashAllowed::new(confirmed.to_vec()));
    env.fake.assert_conservation(before, &moved);
    env.fake.assert_no_other_write(before);
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

/// [`finish`] for a test whose own mutations (another client's star or draft) touched `touched` on the fake.
pub async fn finish_touching(env: Env, before: &Snapshot, confirmed: &[u32], touched: &[u32]) {
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    env.fake
        .assert_trash_moves_only(&TrashAllowed::new(confirmed.to_vec()));
    env.fake.assert_conservation(before, &moved);
    env.fake.assert_no_other_write_allowing(before, touched);
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

/// Ends a test that must not have written anything to Gmail.
pub async fn finish_read_only(env: Env) {
    env.fake.assert_read_only();
    assert!(env.fake.move_records().is_empty());
    assert!(env.fake.select_records().is_empty());
    env.fake.assert_no_password_login();
    env.finish().await;
}

/// The live rows of mailbox 0 in the database.
pub fn db_rows(env: &Env) -> u64 {
    store(env).message_count().expect("count")
}
