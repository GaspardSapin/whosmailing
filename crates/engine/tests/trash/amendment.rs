//! The 2026-12-20 amendment: every field of the record is bound by the digest (S7-7), a batch that does not protect
//! starred mail or drafts is refused even for a dry run (S7-2), a `v` 1 record is expired (D22), and a search over 256
//! characters is a bad request (S7-3).

use rusqlite::Connection;
use serde_json::{Value, json};
use whosmailing_bridge::{TrashPlanRequest, TrashStage};
use whosmailing_engine::{AccountRef, ApplyOptions, EngineError, PlanOptions, TrashProblem};
use whosmailing_store::TRASH_BATCHES_TABLE;

use crate::rig::*;

fn rule(env: &Env, batch: i64) -> Value {
    serde_json::from_str(&store(env).trash_move_rule_json(batch).unwrap().3).unwrap()
}

fn write_rule(env: &Env, batch: i64, v: &Value) {
    Connection::open(&env.db)
        .unwrap()
        .execute(
            &format!("UPDATE {TRASH_BATCHES_TABLE} SET rule_json = ?1 WHERE id = ?2"),
            (v.to_string(), batch),
        )
        .unwrap();
}

fn problem<T: std::fmt::Debug>(r: Result<T, EngineError>) -> TrashProblem {
    match r {
        Err(EngineError::Trash(p)) => p,
        other => panic!("expected a trash move refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn editing_any_field_of_the_record_breaks_the_code() {
    let env = base(500, 800, 91).await;
    let p = plan_ok(&env).await;
    let original = rule(&env, p.batch_id);
    let edits: Vec<(&str, Value)> = vec![
        ("label", json!("other")),
        ("count", json!(original["count"].as_u64().unwrap() + 1)),
        ("bytes", json!(original["bytes"].as_u64().unwrap() + 1)),
        (
            "firstDay",
            json!(original["firstDay"].as_u64().unwrap().saturating_sub(1)),
        ),
        ("lastDay", json!(original["lastDay"].as_u64().unwrap() + 1)),
        ("protectStarred", json!(false)),
        ("protectDrafts", json!(false)),
        ("axis", json!("sender")),
        (
            "uidvalidity",
            json!(original["uidvalidity"].as_u64().unwrap() + 1),
        ),
        ("lastSyncAt", json!(5)),
        ("exclusions", json!({"starred": 99, "drafts": 0, "sent": 0})),
        ("sample", json!([])),
    ];
    for (field, value) in edits {
        let mut v = original.clone();
        if v[field] == value {
            continue;
        }
        v[field] = value;
        write_rule(&env, p.batch_id, &v);
        for code in [None, Some(p.confirm_code.as_str())] {
            let r = apply(&env, p.batch_id, code, apply_opts()).await;
            let got = problem(r);
            assert!(
                matches!(
                    got,
                    TrashProblem::PlanChanged | TrashProblem::FullScanNeeded
                ),
                "{field}: {got:?}"
            );
        }
    }
    write_rule(&env, p.batch_id, &original);
    assert!(apply(&env, p.batch_id, None, apply_opts()).await.is_ok());
    assert!(moved_uids(&env).is_empty());
    finish_read_only(env).await;
}

#[tokio::test]
async fn an_unprotected_batch_is_refused_for_a_dry_run_too_and_reports_no_code() {
    let env = base(600, 900, 92).await;
    let (query, node) = busiest_domain(&env);
    let p = env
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
        .unwrap();
    for code in [None, Some(p.confirm_code.as_str())] {
        let e = apply(&env, p.batch_id, code, apply_opts())
            .await
            .unwrap_err();
        assert_eq!(problem(Err::<(), _>(e)), TrashProblem::UnprotectedPlan);
    }
    assert_eq!(
        env.engine.scan_status().trash.map(|s| s.stage),
        Some(TrashStage::Verifying)
    );
    // The CLI says it knows: the dry run goes through and reports the code.
    let allow = ApplyOptions {
        allow_unprotected_starred: true,
        ..apply_opts()
    };
    let report = apply(&env, p.batch_id, None, allow).await.unwrap();
    assert_eq!(verify_report(&report).confirm_code, p.confirm_code);
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_record_without_draft_protection_is_never_applied_even_by_the_cli() {
    let env = base(500, 800, 93).await;
    let p = plan_ok(&env).await;
    // The edit also breaks the digest, so recompute nothing: the point is that PlanChanged comes first and nothing moves.
    let mut v = rule(&env, p.batch_id);
    v["protectDrafts"] = json!(false);
    write_rule(&env, p.batch_id, &v);
    let allow = ApplyOptions {
        allow_unprotected_starred: true,
        ..apply_opts()
    };
    let r = apply(&env, p.batch_id, Some(&p.confirm_code), allow).await;
    assert_eq!(problem(r), TrashProblem::PlanChanged);
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_v1_record_is_plan_expired() {
    let env = base(500, 800, 94).await;
    let p = plan_ok(&env).await;
    let v2 = rule(&env, p.batch_id);
    let v1 = json!({
        "v": 1, "label": v2["label"], "axis": v2["axis"], "accountId": v2["accountId"],
        "mailbox": v2["mailbox"], "uidvalidity": v2["uidvalidity"], "count": v2["count"],
        "bytes": v2["bytes"], "firstDay": v2["firstDay"], "lastDay": v2["lastDay"],
        "exclusions": {"starred": 0, "drafts": 0, "sent": 0, "protectStarred": true},
        "lastSyncAt": v2["lastSyncAt"], "digest": v2["digest"],
    });
    write_rule(&env, p.batch_id, &v1);
    for code in [None, Some(p.confirm_code.as_str())] {
        let r = apply(&env, p.batch_id, code, apply_opts()).await;
        let e = r.unwrap_err();
        assert_eq!(
            e.to_backend_error()
                .details
                .and_then(|d| d.get("reason").cloned()),
            Some(whosmailing_bridge::DetailValue::Text("planExpired".into()))
        );
    }
    finish_read_only(env).await;
}

#[tokio::test]
async fn a_search_over_256_characters_is_a_bad_request_before_any_work() {
    let env = base(300, 500, 95).await;
    let (mut query, node) = busiest_domain(&env);
    query.search = Some("x".repeat(257));
    let r = env
        .engine
        .trash_plan(
            AccountRef::Id(1),
            TrashPlanRequest {
                account_id: 1,
                query: query.clone(),
                node,
            },
            PlanOptions::default(),
        )
        .await;
    assert_eq!(r.unwrap_err().code(), "badRequest");
    // 256 is fine, and the search never changes the plan: the node's rows ignore it.
    query.search = Some("y".repeat(256));
    let with = env
        .engine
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
        .unwrap();
    let without = plan_ok(&env).await;
    assert_eq!(
        (with.count, with.confirm_code.clone()),
        (without.count, without.confirm_code.clone())
    );
    finish_read_only(env).await;
}

/// P5: a plan takes `<db>.lock` without waiting, so another process's run cannot have its Draft superseded.
#[tokio::test]
async fn a_plan_while_another_process_holds_the_lock_is_busy_and_writes_nothing() {
    let env = base(400, 600, 96).await;
    let first = plan_ok(&env).await;
    let held = whosmailing_store::DbLock::acquire(&env.db).expect("take the lock");
    let e = plan(&env).await.unwrap_err();
    assert!(matches!(e, EngineError::DatabaseBusy), "{e:?}");
    assert_eq!(e.code(), "busy");
    drop(held);
    // The Draft the other process could have been confirming is untouched, and a plan alone works again.
    assert_eq!(
        store(&env).trash_move_batch_state(first.batch_id).unwrap(),
        whosmailing_store::BatchState::Draft
    );
    let again = plan_ok(&env).await;
    assert_ne!(again.batch_id, first.batch_id);
    finish_read_only(env).await;
}
