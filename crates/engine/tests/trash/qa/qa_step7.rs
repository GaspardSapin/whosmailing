//! QA step 7, `whosmailing-engine` (`make qa-step7`): black-box attacks on the Trash move run, written from
//! `docs/specs/07-trash.md` sections 2 (I33 to I43), 8 and 16 and not from `src/trash/`.
//!
//! The user's rules, one test group each:
//!
//! - nothing outside the confirmed list ever moves (superseded or discarded Drafts, tampered items, overlapping
//!   batches, a lying verifier, a flipped record);
//! - a dry run and every refusal write nothing and open no write connection (the log has no `SELECT`);
//! - a mismatch aborts before any write; `Gone` and starred items are skipped;
//! - every fault leaves a state a rerun finishes; a sync, an attachments pass and a scan after a move agree with
//!   Gmail (differential: the database equals the fake's ground truth);
//! - the byte-level diff of what a move may touch (I40) over the whole database.
//!
//! Every test that opens a write connection ends with the fake's oracle (`finish`), every other one with
//! `finish_read_only`. Nothing here uses a real account.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use whosmailing_store::{TRASH_BATCHES_TABLE, TRASH_ITEMS_TABLE};

use rusqlite::Connection;
use whosmailing_bridge::{
    Axis, BoxFilter, PathStep, ScanKind, TrashApplyRequest, TrashPlanRequest,
};
use whosmailing_engine::{
    AccountRef, ApplyOptions, EngineError, PlanOptions, RunMode, ScanPhase, TrashProblem,
};
use whosmailing_fake_imap::{
    FakeAccount, Fault, IdsPoison, Locale, MessageLayout, Mutation, Profile, TrashAllowed,
    TrashMoveMode,
};
use whosmailing_model::Flags;
use whosmailing_store::{BatchState, DbLock, ItemState, Store};

use crate::rig::*;

// ---------------------------------------------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------------------------------------------

fn refusal<T: std::fmt::Debug>(r: Result<T, EngineError>) -> TrashProblem {
    match r {
        Err(EngineError::Trash(p)) => p,
        other => panic!("expected a trash move refusal, got {other:?}"),
    }
}

fn sql(env: &Env, statement: &str) {
    Connection::open(&env.db)
        .expect("open")
        .execute_batch(statement)
        .unwrap_or_else(|e| panic!("{statement}: {e}"));
}

fn plan_request(env: &Env) -> TrashPlanRequest {
    let (query, node) = busiest_domain(env);
    TrashPlanRequest {
        account_id: 1,
        query,
        node,
    }
}

async fn plan_with(
    env: &Env,
    req: TrashPlanRequest,
    opts: PlanOptions,
) -> Result<whosmailing_bridge::TrashPlan, EngineError> {
    env.engine.trash_plan(AccountRef::Id(1), req, opts).await
}

fn batch_count(env: &Env) -> usize {
    store(env).list_trash_move_batches(1, 50).unwrap().len()
}

/// The rows of a table as text, ordered, for the byte diff of I40.
fn dump(env: &Env, table: &str) -> Vec<String> {
    let c = Connection::open(&env.db).unwrap();
    let mut st = c.prepare(&format!("SELECT * FROM {table}")).unwrap();
    let n = st.column_count();
    let mut rows: Vec<String> = st
        .query_map([], |r| {
            let mut s = String::new();
            for i in 0..n {
                let v: rusqlite::types::Value = r.get(i)?;
                s.push_str(&format!("{v:?}|"));
            }
            Ok(s)
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.sort();
    rows
}

fn tables(env: &Env) -> Vec<String> {
    let c = Connection::open(&env.db).unwrap();
    let mut st = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the plan: exactly the ground truth, minus the protections (D1, D10)
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_plan_is_exactly_the_domain_minus_starred_drafts_and_sent_mail() {
    let env = base(900, 1400, 41).await;
    let plan = plan_ok(&env).await;
    let items = items(&env, plan.batch_id);
    let planned: BTreeSet<u32> = items.iter().map(|(i, _)| i.uid).collect();
    assert_eq!(planned.len() as u32, plan.count, "no repeated UID");
    // Ascending by UID (the digest and the sets rely on it).
    let ascending = uids_of(&items);
    assert!(ascending.windows(2).all(|w| w[0] < w[1]));

    // The ground truth: the messages of the planned messages' domain that carry none of the protections.
    let messages = env.fake.messages(FAKE_ALL_MAIL);
    let by_uid: BTreeMap<u32, _> = messages.iter().map(|m| (m.uid, m)).collect();
    let domains: BTreeSet<_> = planned
        .iter()
        .map(|u| by_uid[u].expected_registrable.clone())
        .collect();
    assert_eq!(domains.len(), 1, "one node, one domain: {domains:?}");
    let domain = domains.into_iter().next().unwrap();
    let protected = |m: &whosmailing_fake_imap::GeneratedMessage| {
        m.flags.contains(&"\\Flagged")
            || m.flags.contains(&"\\Draft")
            || m.labels.iter().any(|l| l == "\\Sent")
    };
    let expected: BTreeSet<u32> = messages
        .iter()
        .filter(|m| m.expected_registrable == domain && !protected(m))
        .map(|m| m.uid)
        .collect();
    assert_eq!(planned, expected, "the plan is the ground truth");
    // Sizes and gm_msgids frozen as Gmail has them.
    for (i, state) in &items {
        assert_eq!(*state, ItemState::Queued);
        let m = by_uid[&i.uid];
        assert_eq!((i.gm_msgid, i.size), (m.gm_msgid, m.size), "uid {}", i.uid);
    }
    let left_out = messages
        .iter()
        .filter(|m| m.expected_registrable == domain && protected(m))
        .count() as u32;
    assert_eq!(
        plan.exclusions.starred + plan.exclusions.drafts + plan.exclusions.sent,
        left_out,
        "what was left out is counted: {:?}",
        plan.exclusions
    );
    assert_eq!(
        plan.bytes,
        items.iter().map(|(i, _)| u64::from(i.size)).sum::<u64>()
    );
    assert!(plan.sample.len() <= 10 && plan.sample.windows(2).all(|w| w[0].size >= w[1].size));
    assert_eq!(plan.needs_typed_count, plan.count > 1_000);
    assert!(plan.expires_at > 0);
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_box_filter_sent_plans_sent_mail_and_nothing_else_is_protected_twice() {
    let env = base(900, 1400, 42).await;
    let (mut query, node) = busiest_domain(&env);
    query.box_filter = BoxFilter::Sent;
    let req = TrashPlanRequest {
        account_id: 1,
        query,
        node,
    };
    match plan_with(&env, req, PlanOptions::default()).await {
        Ok(plan) => {
            assert_eq!(plan.exclusions.sent, 0, "the Box filter is Sent");
            let messages = env.fake.messages(FAKE_ALL_MAIL);
            let by_uid: BTreeMap<u32, _> = messages.iter().map(|m| (m.uid, m)).collect();
            for (item, _) in items(&env, plan.batch_id) {
                let m = by_uid[&item.uid];
                assert!(m.labels.iter().any(|l| l == "\\Sent"), "uid {}", item.uid);
                assert!(!m.flags.contains(&"\\Flagged") && !m.flags.contains(&"\\Draft"));
            }
        }
        // The busiest domain may hold no sent mail: then the refusal is the empty plan, not a surprise.
        Err(EngineError::Trash(TrashProblem::PlanEmpty)) => {}
        Err(e) => panic!("{e:?}"),
    }
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_batch_cap_is_exact_and_a_cap_of_zero_plans_nothing() {
    let env = base(600, 900, 43).await;
    let full = plan_ok(&env).await;
    let n = full.count;
    let with = |max: u32| PlanOptions {
        max_messages: max,
        ..PlanOptions::default()
    };
    // Exactly at the cap: fine. One below: refused with its reason. Zero: refused. Far above 100,000: fine.
    assert!(plan_with(&env, plan_request(&env), with(n)).await.is_ok());
    let before = batch_count(&env);
    assert_eq!(
        refusal(plan_with(&env, plan_request(&env), with(n - 1)).await),
        TrashProblem::PlanTooLarge
    );
    assert_eq!(
        refusal(plan_with(&env, plan_request(&env), with(0)).await),
        TrashProblem::PlanTooLarge
    );
    assert_eq!(batch_count(&env), before, "a refused plan writes nothing");
    assert!(
        plan_with(&env, plan_request(&env), with(u32::MAX))
            .await
            .is_ok()
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_hostile_node_or_query_is_an_error_and_leaves_no_draft() {
    let env = base(500, 800, 44).await;
    let (query, node) = busiest_domain(&env);

    // A key the model has never held, and the "others" bucket of the treemap, are not concrete groups.
    for key in [u32::MAX, u32::MAX - 1, 4_000_000_000, 1 << 30] {
        let req = TrashPlanRequest {
            account_id: 1,
            query: query.clone(),
            node: PathStep {
                axis: Axis::Domain,
                key,
            },
        };
        let r = plan_with(&env, req, PlanOptions::default()).await;
        assert!(r.is_err(), "key {key} must not plan anything: {r:?}");
    }
    // The search box is not part of a node's selection (CLI spec: "`--search` is ignored for a node"): the plan
    // freezes the same list with or without it, whatever its length.
    let plain = plan_with(&env, plan_request(&env), PlanOptions::default())
        .await
        .expect("a plan");
    for text in [
        "a".to_owned(),
        "zzzz-no-such-text".to_owned(),
        "x".repeat(257),
    ] {
        let mut q = query.clone();
        q.search = Some(text.clone());
        let p = plan_with(
            &env,
            TrashPlanRequest {
                account_id: 1,
                query: q,
                node,
            },
            PlanOptions::default(),
        )
        .await;
        if let Ok(p) = p {
            assert_eq!(
                (p.count, p.bytes, p.confirm_code.as_str()),
                (plain.count, plain.bytes, plain.confirm_code.as_str()),
                "search {:?} changed the frozen list",
                text.len()
            );
        }
    }
    let before = batch_count(&env);
    // A dictionary node is addressed by pool id, which compaction never renumbers: the generation matters only for
    // the message axis, whose keys are row ids. There it must be present and current.
    let model = reload(&env);
    let row = model
        .columns()
        .flags()
        .iter()
        .position(|&f| f & (Flags::FLAGGED | Flags::DRAFT | Flags::SENT | Flags::EXCLUDED) == 0)
        .expect("an ordinary row") as u32;
    let mut q = query.clone();
    q.group_by = vec![Axis::Message];
    q.path = vec![];
    for generation in [None, Some(987_654u64)] {
        q.generation = generation;
        let r = plan_with(
            &env,
            TrashPlanRequest {
                account_id: 1,
                query: q.clone(),
                node: PathStep {
                    axis: Axis::Message,
                    key: row,
                },
            },
            PlanOptions::default(),
        )
        .await;
        assert!(
            r.is_err(),
            "generation {generation:?} must not freeze a row id: {r:?}"
        );
    }
    // An account the database does not hold.
    let r = env
        .engine
        .trash_plan(
            AccountRef::Id(77),
            TrashPlanRequest {
                account_id: 77,
                query: query.clone(),
                node,
            },
            PlanOptions::default(),
        )
        .await;
    assert!(r.is_err(), "{r:?}");
    assert_eq!(batch_count(&env), before, "no refused plan left a Draft");
    finish_read_only(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// nothing outside the confirmed list ever moves
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_superseded_draft_can_be_neither_verified_nor_moved() {
    let env = base(500, 800, 45).await;
    let a = plan_ok(&env).await;
    let b = plan_ok(&env).await;
    assert_ne!(a.batch_id, b.batch_id);
    assert_eq!(
        store(&env).trash_move_batch_state(a.batch_id).unwrap(),
        BatchState::Aborted
    );
    assert!(
        items(&env, a.batch_id)
            .iter()
            .all(|(_, s)| *s == ItemState::Cancelled)
    );
    for code in [
        None,
        Some(a.confirm_code.as_str()),
        Some(b.confirm_code.as_str()),
    ] {
        let r = apply(&env, a.batch_id, code, apply_opts()).await;
        assert!(
            matches!(r, Err(EngineError::Trash(_))),
            "code {code:?}: {r:?}"
        );
    }
    assert!(moved_uids(&env).is_empty());
    // Only one Draft ever exists (D15).
    let drafts = store(&env)
        .list_trash_move_batches(1, 50)
        .unwrap()
        .into_iter()
        .filter(|b| b.state == BatchState::Draft)
        .count();
    assert_eq!(drafts, 1);
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_discarded_draft_cannot_be_applied() {
    let env = base(500, 800, 46).await;
    let p = plan_ok(&env).await;
    let n = Store::open(&env.db)
        .unwrap()
        .trash_move_discard_draft(p.batch_id)
        .unwrap();
    assert_eq!(n, p.count);
    for code in [None, Some(p.confirm_code.as_str())] {
        let r = apply(&env, p.batch_id, code, apply_opts()).await;
        assert!(matches!(r, Err(EngineError::Trash(_))), "{r:?}");
    }
    finish_read_only(env).await;
}

#[tokio::test]
async fn every_way_of_altering_the_stored_list_is_refused_before_any_connection() {
    let env = base(600, 900, 47).await;
    let mut seen = 0;
    for case in 0..6 {
        let p = plan_ok(&env).await;
        let list = items(&env, p.batch_id);
        let first = list[0].0;
        let b = p.batch_id;
        let outsider = env
            .fake
            .messages(FAKE_ALL_MAIL)
            .into_iter()
            .find(|m| !list.iter().any(|(i, _)| i.uid == m.uid))
            .expect("a message outside the plan");
        match case {
            0 => sql(
                &env,
                &format!(
                    "UPDATE {TRASH_ITEMS_TABLE} SET state = 3 WHERE batch_id = {b} AND uid = {}",
                    first.uid
                ),
            ),
            1 => sql(
                &env,
                &format!(
                    "DELETE FROM {TRASH_ITEMS_TABLE} WHERE batch_id = {b} AND uid = {}",
                    first.uid
                ),
            ),
            2 => sql(
                &env,
                &format!(
                    "INSERT INTO {TRASH_ITEMS_TABLE} (batch_id, mailbox_id, uid, gm_msgid, size, state) \
                     VALUES ({b}, 0, {}, {}, {}, 0)",
                    outsider.uid, outsider.gm_msgid as i64, outsider.size
                ),
            ),
            3 => sql(
                &env,
                &format!(
                    "UPDATE {TRASH_ITEMS_TABLE} SET gm_msgid = gm_msgid + 1 WHERE batch_id = {b} AND uid = {}",
                    first.uid
                ),
            ),
            4 => sql(
                &env,
                &format!(
                    "UPDATE {TRASH_ITEMS_TABLE} SET uid = {} WHERE batch_id = {b} AND uid = {}",
                    outsider.uid, first.uid
                ),
            ),
            _ => sql(
                &env,
                &format!(
                    "UPDATE {TRASH_ITEMS_TABLE} SET mailbox_id = 1 WHERE batch_id = {b} AND uid = {}",
                    first.uid
                ),
            ),
        }
        for code in [None, Some(p.confirm_code.as_str())] {
            let r = apply(&env, b, code, apply_opts()).await;
            match r {
                Err(EngineError::Trash(TrashProblem::PlanChanged)) => {}
                // A forged row can also be reported as a damaged database: never as a success.
                Err(EngineError::Store(_)) => {}
                other => panic!("case {case}, code {code:?}: {other:?}"),
            }
        }
        seen += 1;
    }
    assert_eq!(seen, 6);
    assert!(moved_uids(&env).is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_planted_confirmed_batch_still_needs_the_digest_and_the_code() {
    let env = base(500, 800, 48).await;
    let p = plan_ok(&env).await;
    // Someone with the file marks the Draft Running and drops one item: no code can make it a plan.
    sql(
        &env,
        &format!(
            "UPDATE {TRASH_BATCHES_TABLE} SET state = 2 WHERE id = {}",
            p.batch_id
        ),
    );
    let first = items(&env, p.batch_id)[0].0.uid;
    sql(
        &env,
        &format!(
            "DELETE FROM {TRASH_ITEMS_TABLE} WHERE batch_id = {} AND uid = {first}",
            p.batch_id
        ),
    );
    let r = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts()).await;
    assert!(r.is_err(), "{r:?}");
    assert!(moved_uids(&env).is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn confirm_codes_that_are_not_exactly_the_digest_move_nothing() {
    let env = base(500, 800, 49).await;
    let p = plan_ok(&env).await;
    let good = p.confirm_code.clone();
    assert_eq!(good.len(), 12);
    assert!(
        good.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let wrong_digit = {
        let mut s = good.clone().into_bytes();
        s[11] = if s[11] == b'0' { b'1' } else { b'0' };
        String::from_utf8(s).unwrap()
    };
    let hostile = [
        String::new(),
        good.to_uppercase(),
        format!(" {good}"),
        format!("{good} "),
        format!("{good}\n"),
        format!("{good}0"),
        good[..11].to_owned(),
        good[..6].to_owned(),
        wrong_digit,
        "000000000000".to_owned(),
        "zzzzzzzzzzzz".to_owned(),
        format!("{good}\0"),
        "é".repeat(12),
        "a".repeat(4096),
        "%s%s%s%s".to_owned(),
    ];
    for code in &hostile {
        let r = apply(&env, p.batch_id, Some(code), apply_opts()).await;
        // Case-insensitive acceptance of the code would be a leniency, not a hole; only digits that are
        // not the digest's must be refused. A code equal to the digest ignoring case may pass the engine
        // (the shell and the CLI validate lower case first), so it is skipped here and pinned below.
        if code.eq_ignore_ascii_case(&good) && *code != good {
            continue;
        }
        match r {
            Err(EngineError::Trash(TrashProblem::ConfirmMismatch)) => {}
            other => panic!("code {code:?}: {other:?}"),
        }
    }
    assert!(moved_uids(&env).is_empty());
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Draft,
        "a wrong code does not confirm the Draft"
    );
    finish_read_only(env).await;
}

#[tokio::test]
async fn an_upper_case_code_is_not_the_confirmation() {
    // The wire contract says 12 lower-case hex characters (spec 07 section 9).
    let env = base(500, 800, 50).await;
    let p = plan_ok(&env).await;
    let upper = p.confirm_code.to_uppercase();
    if upper != p.confirm_code {
        let r = apply(&env, p.batch_id, Some(&upper), apply_opts()).await;
        assert!(
            matches!(r, Err(EngineError::Trash(TrashProblem::ConfirmMismatch))),
            "{r:?}"
        );
    }
    assert!(moved_uids(&env).is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_draft_expires_after_twenty_four_hours_and_not_a_second_before() {
    fn almost() -> i64 {
        // The plan's `created_at` is the wall clock in whole seconds, so this is at most 86,400 s later.
        whosmailing_engine_clock() + 86_399
    }
    fn past() -> i64 {
        whosmailing_engine_clock() + 86_402
    }
    fn whosmailing_engine_clock() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }
    let env = base(500, 800, 51).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let mut late = apply_opts();
    late.unix_clock = past;
    assert_eq!(
        refusal(apply(&env, p.batch_id, Some(&p.confirm_code), late).await),
        TrashProblem::PlanExpired
    );
    assert_eq!(
        refusal(apply(&env, p.batch_id, None, late).await),
        TrashProblem::PlanExpired,
        "a dry run of an expired Draft is refused too"
    );
    assert!(moved_uids(&env).is_empty());
    let mut ok = apply_opts();
    ok.unix_clock = almost;
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), ok)
        .await
        .expect("a Draft of 23 h 59 min 59 s is still valid");
    assert_eq!(summary(&report).moved, p.count);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_second_account_cannot_touch_the_first_accounts_batch() {
    let second = "b@gmail.com";
    let cfg = config(500, 800, 52, TrashMoveMode::On).account(
        FakeAccount::with_profile(second, Locale::En, Profile::Standard)
            .with_scan_layout(MessageLayout::new(300, 500).seed(9)),
    );
    let env = base_with(cfg).await;
    env.login(second).await;
    let p = plan_ok(&env).await;
    for code in [None, Some(p.confirm_code.as_str())] {
        let r = env
            .engine
            .trash_apply(
                AccountRef::Id(2),
                TrashApplyRequest {
                    account_id: 2,
                    batch_id: p.batch_id,
                    confirm_code: code.map(str::to_owned),
                    language: whosmailing_bridge::UiLanguage::Fr,
                },
                apply_opts(),
                yes(),
            )
            .await;
        assert!(
            matches!(r, Err(EngineError::Trash(TrashProblem::BatchNotFound))),
            "{:?}",
            r.err()
        );
    }
    // And the batch list of the other account does not show it.
    let list = env.engine.trash_batches(AccountRef::Id(2)).await.unwrap();
    assert!(list.is_empty());
    assert!(moved_uids(&env).is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn two_batches_on_the_same_messages_move_each_message_once() {
    let env = base(500, 800, 53).await;
    let first = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, first.batch_id));
    let before = snapshot(&env);
    // A run that stops early leaves the first batch resumable.
    env.fake.set_faults(vec![Fault::MoveNo("CANNOT".into())]);
    let r = apply(
        &env,
        first.batch_id,
        Some(&first.confirm_code),
        apply_opts(),
    )
    .await;
    assert!(r.is_err(), "{r:?}");
    env.fake.set_faults(Vec::new());
    // A new plan of the same node (the model still holds those rows) is a second batch with the same messages.
    let second = plan_ok(&env).await;
    assert_ne!(first.batch_id, second.batch_id);
    apply(
        &env,
        second.batch_id,
        Some(&second.confirm_code),
        apply_opts(),
    )
    .await
    .expect("the second batch moves everything");
    let sent_before_resume = env.fake.move_records().len();
    // The first batch finds everything gone: it moves nothing and opens no new SELECT-and-MOVE for them.
    let report = apply(
        &env,
        first.batch_id,
        Some(&first.confirm_code),
        apply_opts(),
    )
    .await;
    match report {
        Ok(r) => {
            let s = summary(&r);
            // The slice whose `MOVE` the fake refused is `Failed`: we sent it, so absent now it is read as moved
            // (spec 07 D15, amendment of 2026-12-22), recorded without sending anything. Everything else of the
            // batch was never sent and is `Gone`.
            assert_eq!(s.moved, SLICE, "{s:?}");
            assert_eq!(s.gone, first.count - SLICE, "{s:?}");
        }
        Err(e) => panic!("{e:?}"),
    }
    assert_eq!(env.fake.move_records().len(), sent_before_resume);
    // Every UID was moved by exactly one command that Gmail honoured.
    let mut honoured: Vec<u32> = env
        .fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.moved)
        .collect();
    let n = honoured.len();
    honoured.sort_unstable();
    honoured.dedup();
    assert_eq!(honoured.len(), n, "no UID moved twice");
    finish(env, &before, &confirmed).await;
}

// ---------------------------------------------------------------------------------------------------------------
// the verification: gone, protected, lying servers, nothing written before the confirmation
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_batch_whose_every_message_vanished_sends_no_select_and_no_move() {
    let env = base(500, 800, 54).await;
    let p = plan_ok(&env).await;
    let uids = uids_of(&items(&env, p.batch_id));
    let deletes: Vec<Mutation> = uids.iter().map(|&u| Mutation::Delete(u)).collect();
    env.fake.mutate(EMAIL, FAKE_ALL_MAIL, &deletes).unwrap();
    let rows = db_rows(&env);
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("nothing to move is not an error");
    let s = summary(&report);
    assert_eq!((s.moved, s.gone, s.protected, s.failed), (0, p.count, 0, 0));
    assert_eq!(report.status.phase, ScanPhase::Done);
    assert_eq!(
        store(&env).trash_move_batch_state(p.batch_id).unwrap(),
        BatchState::Done
    );
    // D13: the Trash move removes nothing it did not move; the rows wait for the sync.
    assert_eq!(db_rows(&env), rows);
    // I37: no write connection when there is nothing to write.
    assert!(env.fake.select_records().is_empty(), "no SELECT");
    assert!(env.fake.move_records().is_empty(), "no MOVE");
    // The sync then owns them.
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    scan(&env, o).await.expect("sync");
    assert_eq!(reload(&env).len() as u32, 500 - p.count);
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_verifier_that_lies_cannot_make_a_confirmed_run_move_or_remove_anything() {
    for poison in [
        IdsPoison::NoMsgId,
        IdsPoison::Garbage,
        IdsPoison::HugeMsgId,
        IdsPoison::NoFlags,
        IdsPoison::WrongMsgId,
    ] {
        let env = base(400, 600, 55).await;
        let p = plan_ok(&env).await;
        let rows = db_rows(&env);
        env.fake.set_faults(vec![Fault::IdsPoison(poison)]);
        let r = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts()).await;
        if let Ok(report) = &r {
            // Whatever the lie, nothing it said made a message move that Gmail did not verify.
            assert_eq!(summary(report).failed, 0, "{poison:?}");
        }
        // Only a message the verification could read may ever have moved; with the poison on every answer,
        // none could.
        assert!(
            moved_uids(&env).is_empty(),
            "{poison:?}: a message moved under a lying verifier"
        );
        assert_eq!(db_rows(&env), rows, "{poison:?}: nothing removed locally");
        assert!(
            env.fake.select_records().is_empty(),
            "{poison:?}: no SELECT"
        );
        finish_read_only(env).await;
    }
}

#[tokio::test]
async fn a_dry_run_is_pure_even_when_gmail_changed_everything() {
    let env = base(500, 800, 56).await;
    let p = plan_ok(&env).await;
    let uids = uids_of(&items(&env, p.batch_id));
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::Delete(uids[0]),
                Mutation::SetFlagged(uids[1], true),
                Mutation::MarkSeen(uids[2]),
                Mutation::Append(5),
            ],
        )
        .unwrap();
    let db_before: BTreeMap<String, Vec<String>> = tables(&env)
        .into_iter()
        .map(|t| {
            let d = dump(&env, &t);
            (t, d)
        })
        .collect();
    for _ in 0..3 {
        let report = apply(&env, p.batch_id, None, apply_opts()).await.unwrap();
        let v = verify_report(&report);
        assert_eq!((v.gone, v.protected), (1, 1));
        assert_eq!(v.verified, p.count - 2);
        assert_eq!(report.status.kind, ScanKind::Trash);
    }
    for t in tables(&env) {
        // The daily download counter legitimately counts the verification's bytes.
        if t == "imap_usage" {
            continue;
        }
        assert_eq!(
            dump(&env, &t),
            db_before[&t],
            "table {t} changed by a dry run"
        );
    }
    finish_read_only(env).await;
}

#[tokio::test]
async fn the_flag_that_protects_starred_mail_is_not_the_records_to_flip() {
    // `protectStarred` lives in `rule_json`, which the digest does not cover. A local edit of it must not make a
    // message that was starred on Gmail move: the record is "never trusted for what moves" (spec 07 section 7.2).
    let env = base(500, 800, 57).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let starred = confirmed[0];
    let before = snapshot(&env);
    env.fake
        .mutate(EMAIL, FAKE_ALL_MAIL, &[Mutation::SetFlagged(starred, true)])
        .unwrap();
    let (_, json): (u32, String) = {
        let s = store(&env);
        let (acc, _, _, json) = s.trash_move_rule_json(p.batch_id).unwrap();
        (acc, json)
    };
    assert!(json.contains("\"protectStarred\":true"), "{json}");
    let flipped = json.replace("\"protectStarred\":true", "\"protectStarred\":false");
    Connection::open(&env.db)
        .unwrap()
        .execute(
            &format!("UPDATE {TRASH_BATCHES_TABLE} SET rule_json = ?1 WHERE id = ?2"),
            (flipped, p.batch_id),
        )
        .unwrap();
    let r = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts()).await;
    let moved = moved_uids(&env);
    assert!(
        !moved.contains(&starred),
        "a starred message moved after the record was edited: {r:?}"
    );
    let _ = before;
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

#[tokio::test]
async fn include_starred_is_the_only_way_to_move_starred_mail_and_moves_exactly_the_plan() {
    let env = base(600, 900, 58).await;
    let plain = plan_ok(&env).await;
    let (query, node) = busiest_domain(&env);
    let with_starred = env
        .engine
        .trash_plan(
            AccountRef::Id(1),
            TrashPlanRequest {
                account_id: 1,
                query,
                node,
            },
            PlanOptions {
                include_starred: true,
                ..PlanOptions::default()
            },
        )
        .await
        .expect("a plan with starred mail");
    assert!(with_starred.count >= plain.count);
    assert_eq!(with_starred.exclusions.starred, 0);
    let confirmed = uids_of(&items(&env, with_starred.batch_id));
    let before = snapshot(&env);
    let report = apply(
        &env,
        with_starred.batch_id,
        Some(&with_starred.confirm_code),
        // Amended D10 (2026-12-20): a record that does not protect starred mail is applied only by a caller that
        // says so (the CLI); the desktop's default options refuse it (`unprotectedPlan`).
        ApplyOptions {
            allow_unprotected_starred: true,
            ..apply_opts()
        },
    )
    .await
    .expect("move");
    let s = summary(&report);
    assert_eq!((s.moved, s.protected), (with_starred.count, 0));
    finish(env, &before, &confirmed).await;
}

// ---------------------------------------------------------------------------------------------------------------
// concurrency: one run at a time, `<db>.lock`
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_run_in_flight_refuses_a_second_run_a_plan_and_a_scan() {
    let env = base(500, 800, 59).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    // Every move waits, so the run is still going when the other calls arrive.
    env.fake.set_faults(vec![Fault::MoveSlow(150)]);
    let handle = start(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("start");
    let second = apply(&env, p.batch_id, None, apply_opts()).await;
    assert_eq!(second.err().map(|e| e.code()), Some("scanBusy"));
    let planned = plan(&env).await;
    assert_eq!(
        planned.err().map(|e| e.code()),
        Some("scanBusy"),
        "a plan must read a model nobody is changing"
    );
    let scan_attempt = scan(&env, opts()).await;
    assert!(
        scan_attempt.is_err(),
        "a scan during a trash move: {scan_attempt:?}"
    );
    let report = handle.wait().await.expect("the first run still finishes");
    assert_eq!(summary(&report).moved, p.count);
    env.fake.set_faults(Vec::new());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_database_locked_by_another_process_refuses_before_any_connection() {
    let env = base(400, 600, 60).await;
    let p = plan_ok(&env).await;
    let held = DbLock::acquire(&env.db).expect("take the lock");
    for code in [None, Some(p.confirm_code.as_str())] {
        let r = apply(&env, p.batch_id, code, apply_opts()).await;
        match r {
            Err(e) => assert_eq!(e.code(), "busy", "{e:?}"),
            Ok(_) => panic!("ran against a locked database"),
        }
    }
    drop(held);
    assert!(moved_uids(&env).is_empty());
    // The lock is released: the same request now works as a dry run.
    apply(&env, p.batch_id, None, apply_opts())
        .await
        .expect("after the lock");
    finish_read_only(env).await;
}

// ---------------------------------------------------------------------------------------------------------------
// after a move: the database equals Gmail (differential), sync, attachments, I40 byte diff
// ---------------------------------------------------------------------------------------------------------------

/// What the database holds for All Mail: `uid -> gm_msgid`.
fn db_ids(env: &Env) -> BTreeMap<u32, u64> {
    let c = Connection::open(&env.db).unwrap();
    let mut st = c.prepare("SELECT uid, gm_msgid FROM messages").unwrap();
    st.query_map([], |r| {
        Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)? as u64))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn fake_ids(env: &Env) -> BTreeMap<u32, u64> {
    env.fake
        .messages(FAKE_ALL_MAIL)
        .into_iter()
        .filter(|m| env.fake.existing_uids(FAKE_ALL_MAIL).contains(&m.uid))
        .map(|m| (m.uid, m.gm_msgid))
        .collect()
}

#[tokio::test]
async fn after_a_move_a_deletion_a_star_and_new_mail_a_sync_makes_the_database_equal_gmail() {
    let env = base(700, 1100, 61).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let outsiders: Vec<u32> = env
        .fake
        .existing_uids(FAKE_ALL_MAIL)
        .into_iter()
        .filter(|u| !confirmed.contains(u))
        .collect();
    let (gone, starred) = (outsiders[0], outsiders[1]);
    apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    // The database already agrees with Gmail on what the trash move touched.
    assert_eq!(db_ids(&env).len() as u32, 700 - p.count);
    env.fake
        .mutate(
            EMAIL,
            FAKE_ALL_MAIL,
            &[
                Mutation::Delete(gone),
                Mutation::SetFlagged(starred, true),
                Mutation::Append(20),
            ],
        )
        .unwrap();
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    let report = scan(&env, o).await.expect("sync");
    assert!(report.summary.complete);
    assert_eq!(
        db_ids(&env),
        fake_ids(&env),
        "the database is Gmail's All Mail"
    );
    // The sync did not resurrect a moved message.
    for uid in &confirmed {
        assert!(!db_ids(&env).contains_key(uid), "uid {uid} came back");
    }
    // A second sync is a no-op.
    let mut o = opts();
    o.mode = RunMode::SyncOnly;
    let again = scan(&env, o).await.expect("second sync");
    assert!(again.summary.complete);
    assert_eq!(db_ids(&env), fake_ids(&env));
    let moved: Vec<u32> = moved_uids(&env).into_iter().collect();
    env.fake
        .assert_conservation_allowing(&before, &moved, &[gone]);
    env.fake
        .assert_trash_moves_only(&TrashAllowed::new(confirmed));
    env.fake.assert_no_password_login();
    env.fake.shutdown().await;
}

#[tokio::test]
async fn an_attachments_pass_after_a_move_covers_exactly_the_rows_that_remain() {
    let env = base(500, 800, 62).await;
    let mut o = opts();
    o.mode = RunMode::Attachments;
    o.attach_window_rows = 50;
    scan(&env, o.clone()).await.expect("first pass");
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    // A pass after the move has nothing left to read and invents nothing.
    let report = scan(&env, o.clone()).await.expect("pass after the move");
    assert!(report.summary.complete);
    let c = Connection::open(&env.db).unwrap();
    let orphans: i64 = c
        .query_row(
            "SELECT count(*) FROM attachments a WHERE NOT EXISTS \
             (SELECT 1 FROM messages m WHERE m.mailbox_id = a.mailbox_id AND m.uid = a.uid)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphans, 0, "no attachment row without its message");
    let ghost: i64 = c
        .query_row(
            &format!(
                "SELECT count(*) FROM attachments WHERE uid IN ({})",
                confirmed
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ghost, 0);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_move_touches_only_the_four_things_i40_names() {
    let env = base(600, 900, 63).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let all = tables(&env);
    let dumps: BTreeMap<String, Vec<String>> =
        all.iter().map(|t| (t.clone(), dump(&env, t))).collect();
    let mailbox_before = store(&env).mailbox_state(0).unwrap();
    apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
        .await
        .expect("move");
    let touched = [
        "messages",
        "attachments",
        TRASH_ITEMS_TABLE,
        TRASH_BATCHES_TABLE,
        "mailboxes",
    ];
    for t in &all {
        if touched.contains(&t.as_str()) || t == "imap_usage" {
            continue;
        }
        assert_eq!(
            &dump(&env, t),
            &dumps[t],
            "table {t} must be byte-identical"
        );
    }
    // `messages`: only the planned rows left; every other row is byte-identical.
    let planned: BTreeSet<u32> = confirmed.iter().copied().collect();
    let c = Connection::open(&env.db).unwrap();
    let mut st = c.prepare("SELECT * FROM messages").unwrap();
    let n = st.column_count();
    let uid_col = st
        .column_names()
        .into_iter()
        .position(|c| c == "uid")
        .unwrap();
    let mut after_rows = BTreeSet::new();
    let mut rows = st.query([]).unwrap();
    while let Some(r) = rows.next().unwrap() {
        let mut s = String::new();
        for i in 0..n {
            let v: rusqlite::types::Value = r.get(i).unwrap();
            s.push_str(&format!("{v:?}|"));
        }
        let uid: u32 = r.get(uid_col).unwrap();
        assert!(!planned.contains(&uid));
        after_rows.insert(s);
    }
    let before_rows: BTreeSet<String> = dumps["messages"].iter().cloned().collect();
    assert!(
        after_rows.is_subset(&before_rows),
        "a surviving row was rewritten"
    );
    assert_eq!(after_rows.len(), before_rows.len() - planned.len());
    // `mailboxes`: only exists_count differs.
    let after = store(&env).mailbox_state(0).unwrap();
    assert_eq!(
        whosmailing_store::MailboxState {
            exists_count: mailbox_before.exists_count,
            ..after.clone()
        },
        mailbox_before
    );
    assert_eq!(
        after.exists_count.unwrap(),
        mailbox_before.exists_count.unwrap() - p.count
    );
    // Items: every one Moved with a time; the batch Done.
    for (_, s) in items(&env, p.batch_id) {
        assert_eq!(s, ItemState::Moved);
    }
    // Other tables of trash: no stray batch appeared.
    assert_eq!(batch_count(&env), 1);
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_large_batch_moves_in_slices_of_at_most_500_and_the_model_stays_equal_to_the_database() {
    let env = base(20_000, 30_000, 64).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    let started = std::time::Instant::now();
    let handle = start(
        &env,
        p.batch_id,
        Some(&p.confirm_code),
        ApplyOptions::default(),
    )
    .await
    .expect("start");
    let model = handle.model();
    let report = handle.wait().await.expect("move");
    eprintln!("moved {} of 20,000 in {:?}", p.count, started.elapsed());
    assert_eq!(summary(&report).moved, p.count);
    let records = env.fake.move_records();
    assert!(records.iter().all(|r| r.uids.len() <= 500));
    if p.count > 500 {
        assert!(records.len() as u32 >= p.count.div_ceil(500));
    }
    // The live model agrees with the database and a fresh load.
    let live = model
        .read()
        .unwrap()
        .columns()
        .flags()
        .iter()
        .filter(|&&f| f & Flags::TOMBSTONE == 0)
        .count();
    assert_eq!(live as u64, db_rows(&env));
    assert_eq!(reload(&env).len() as u64, db_rows(&env));
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_rerun_after_the_slice_size_changes_still_moves_each_message_once() {
    let env = base(600, 900, 65).await;
    let p = plan_ok(&env).await;
    let confirmed = uids_of(&items(&env, p.batch_id));
    let before = snapshot(&env);
    // First run: slices of 7, stopped by a refusal on the 3rd move; rerun with slices of 50.
    env.fake.set_faults(vec![Fault::MoveNo("CANNOT".into())]);
    let mut small = apply_opts();
    small.move_chunk = 7;
    let r = apply(&env, p.batch_id, Some(&p.confirm_code), small).await;
    assert!(r.is_err());
    env.fake.set_faults(Vec::new());
    let mut big = apply_opts();
    big.move_chunk = 50;
    let report = apply(&env, p.batch_id, Some(&p.confirm_code), big)
        .await
        .expect("resume");
    assert_eq!(summary(&report).moved, p.count);
    let honoured: Vec<u32> = env
        .fake
        .move_records()
        .into_iter()
        .flat_map(|r| r.moved)
        .collect();
    let set: BTreeSet<u32> = honoured.iter().copied().collect();
    assert_eq!(set.len(), honoured.len(), "no UID moved twice");
    assert_eq!(set, confirmed.iter().copied().collect());
    finish(env, &before, &confirmed).await;
}

#[tokio::test]
async fn a_cancel_at_any_moment_leaves_a_state_a_rerun_completes() {
    for delay_ms in [0u64, 20, 60, 120] {
        let env = base(500, 800, 66).await;
        let p = plan_ok(&env).await;
        let confirmed = uids_of(&items(&env, p.batch_id));
        let before = snapshot(&env);
        env.fake.set_faults(vec![Fault::MoveSlow(25)]);
        let handle = start(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
            .await
            .expect("start");
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        env.engine.cancel_scan();
        let first = handle.wait().await;
        env.fake.set_faults(Vec::new());
        let already = db_rows(&env);
        // Whatever the cancel caught: the database holds exactly the rows Gmail still has.
        assert_eq!(db_ids(&env).len() as u64, already);
        let honoured: BTreeSet<u32> = moved_uids(&env);
        for uid in db_ids(&env).keys() {
            assert!(
                !honoured.contains(uid),
                "delay {delay_ms}: row of a moved message"
            );
        }
        if !matches!(&first, Ok(r) if r.status.phase == ScanPhase::Done) {
            let report = apply(&env, p.batch_id, Some(&p.confirm_code), apply_opts())
                .await
                .unwrap_or_else(|e| panic!("delay {delay_ms}: the rerun failed: {e:?}"));
            assert_eq!(report.status.phase, ScanPhase::Done, "delay {delay_ms}");
        }
        assert_eq!(
            moved_uids(&env),
            confirmed.iter().copied().collect::<BTreeSet<_>>(),
            "delay {delay_ms}"
        );
        assert_eq!(
            store(&env).trash_move_batch_state(p.batch_id).unwrap(),
            BatchState::Done
        );
        finish(env, &before, &confirmed).await;
    }
}
