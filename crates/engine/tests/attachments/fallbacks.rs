//! A pass that cannot run refuses and writes nothing (spec 06 section 8.2).

use crate::rig::*;
use whosmailing_store::Store;

#[tokio::test]
async fn without_a_complete_scan_the_pass_refuses() {
    let env = scan_env_with(config(100, 200, 51, 0), |_| {}).await;
    let result = pass(&env, pass_opts()).await;
    assert_eq!(code(&result), "scanRefused");
    let s = Store::open_read_only(&env.db).unwrap();
    assert!(
        s.list_mailboxes().unwrap().is_empty(),
        "a pass creates no mailbox"
    );
    drop(s);
    assert!(structure_fetches(&env).is_empty());
    env.finish().await;
}

#[tokio::test]
async fn a_changed_uidvalidity_needs_a_full_scan_and_nothing_is_written() {
    let env = base(100, 200, 52, 0).await;
    let d = digest(&env);
    {
        let mut s = Store::open(&env.db).unwrap();
        let mut st = s.mailbox_state(0).unwrap();
        st.uidvalidity += 1;
        s.set_mailbox_state(0, &st).unwrap();
    }
    let result = pass(&env, pass_opts()).await;
    assert_eq!(code(&result), "scanRefused");
    let s = Store::open_read_only(&env.db).unwrap();
    assert_eq!(s.attachments_rev(0).unwrap(), 0);
    assert_eq!(counts(&env).1, 0);
    drop(s);
    assert!(structure_fetches(&env).is_empty());
    finish(env, d).await;
}

#[tokio::test]
async fn a_demo_database_is_refused_before_any_connection() {
    let env = base(50, 100, 53, 0).await;
    {
        let mut s = Store::open(&env.db).unwrap();
        s.set_meta("demo_seed", "1").unwrap();
    }
    let result = pass(&env, pass_opts()).await;
    assert_eq!(code(&result), "scanRefused");
    let d = digest(&env);
    finish(env, d).await;
}
