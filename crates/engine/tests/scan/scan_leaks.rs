//! Invariant I12 for the scan: no token, client secret or text from the server reaches a status, a report, an
//! error, a `Debug` text or the database files. The fake issues sentinel tokens and a sentinel client secret
//! (the pattern of `crates/cli/tests/auth_leaks.rs`), and answers `NO [THROTTLED] Account exceeded ...`.

use crate::common::*;
use whosmailing_engine::AccountRef;
use whosmailing_fake_imap::{
    FakeAccount, FakeConfig, Fault, Locale, MessageLayout, MessageMix, PoisonKind, Profile,
};

const ACCESS: &str = concat!("ya", "29.", "SENTINEL_ACCESS");
const REFRESH: &str = concat!("1", "//", "SENTINEL_REFRESH");
const CLIENT_SECRET: &str = "SENTINEL_CLIENT_SECRET";
/// Words the fake's answers and generated messages carry; none may appear in a status or an error.
const SERVER_TEXT: [&str; 4] = [
    "Account exceeded",
    "bandwidth limits",
    "Too many simultaneous",
    "Success",
];

fn config() -> FakeConfig {
    FakeConfig::default()
        .client("fake-client-id", CLIENT_SECRET)
        .fixed_tokens(ACCESS, REFRESH)
        .account(
            FakeAccount::with_profile(EMAIL, Locale::En, Profile::Standard).with_scan_layout(
                MessageLayout::new(1_000, 1_500).seed(51).mix(MessageMix {
                    hostile_percent: 30,
                    ..MessageMix::default()
                }),
            ),
        )
}

fn assert_clean(what: &str, text: &str) {
    for needle in [ACCESS, REFRESH, CLIENT_SECRET, "SENTINEL"]
        .into_iter()
        .chain(SERVER_TEXT)
    {
        assert!(!text.contains(needle), "{what} holds {needle:?}: {text}");
    }
}

/// Every file of the database directory (the credential directory is the one place a token may live).
fn database_family(env: &Env) -> Vec<(String, Vec<u8>)> {
    let dir = env.db.parent().unwrap();
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap_or_default(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_scan_leaks_no_token_secret_or_server_text() {
    let env = scan_env_with(config(), |_| {}).await;
    let mut texts: Vec<(String, String)> = Vec::new();

    // A normal scan, a scan with a failed chunk, a throttled stop, a refused start.
    let report = scan(&env, opts()).await.unwrap();
    texts.push((
        "report".into(),
        format!("{report:?} {}", serde_json::to_string(&report).unwrap()),
    ));
    let uids = env.fake.existing_uids(FAKE_ALL_MAIL);

    env.fake.set_faults(vec![Fault::PoisonUid {
        uid: uids[10],
        kind: PoisonKind::OversizeLiteral,
    }]);
    let mut o = opts();
    o.restart = true;
    let failed = scan(&env, o).await.unwrap();
    assert_eq!(failed.status.chunks_failed, 1);
    texts.push((
        "failed-chunk report".into(),
        format!("{failed:?} {}", serde_json::to_string(&failed).unwrap()),
    ));

    env.fake.set_faults(vec![Fault::Throttled {
        after_fetches: 2,
        count: 1_000,
    }]);
    let mut o = opts();
    o.restart = true;
    let stopped = scan(&env, o).await.unwrap();
    texts.push((
        "throttled stop".into(),
        format!("{stopped:?} {}", serde_json::to_string(&stopped).unwrap()),
    ));

    env.fake.set_faults(vec![Fault::UidValidityChange {
        after_examines: 1,
        new_value: 99,
    }]);
    let mut o = opts();
    o.restart = true;
    let error = env
        .engine
        .start_scan(AccountRef::Id(1), o)
        .await
        .unwrap()
        .wait()
        .await
        .expect_err("the UIDVALIDITY changed");
    texts.push((
        "error".into(),
        format!("{error:?} {error} {:?}", error.to_backend_error()),
    ));
    texts.push(("status".into(), format!("{:?}", env.engine.scan_status())));
    env.fake.set_faults(Vec::new());

    env.fake.set_faults(vec![Fault::ExistsLie {
        reported: 10_000_001,
    }]);
    let refused = env
        .engine
        .start_scan(AccountRef::Id(1), opts())
        .await
        .unwrap_err();
    texts.push((
        "refusal".into(),
        format!("{refused:?} {refused} {:?}", refused.to_backend_error()),
    ));
    env.fake.set_faults(Vec::new());

    for (what, text) in &texts {
        assert_clean(what, text);
    }
    // The database family never holds a token or the client secret.
    for (name, bytes) in database_family(&env) {
        let text = String::from_utf8_lossy(&bytes);
        for needle in [ACCESS, REFRESH, CLIENT_SECRET] {
            assert!(!text.contains(needle), "{name} holds {needle}");
        }
    }
    env.finish().await;
}
