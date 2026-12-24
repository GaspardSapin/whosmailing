//! BUG-5: the write path refuses every value that SQLite's `SQLITE_LIMIT_LENGTH` (1 MiB for a
//! string, a blob and a whole row) would refuse, with `InvalidInput` and before anything is
//! written, and the load path applies the same limit. Companion of `qa_round3.rs::b01`.

use whosmailing_model::{MessageInput, Model, PartyInput};
use whosmailing_store::{MailboxState, Store, StoreError};

/// The longest display name or label that fits (1 MiB less the 6 bytes of record).
const MAX_NAME: usize = (1 << 20) - 6;

fn one_party(name: &str) -> Model {
    let mut m = Model::new();
    m.append(&[MessageInput {
        uid: 1,
        party: Some(PartyInput {
            addr: "a@x.example",
            name,
            host: "x.example",
            domain: "x.example",
        }),
        ..MessageInput::default()
    }]);
    m
}

fn assert_invalid<T: std::fmt::Debug>(r: Result<T, StoreError>, what: &str, word: &str) {
    match r {
        Err(StoreError::InvalidInput(msg)) => {
            assert!(msg.contains(word) && msg.contains("limit"), "{what}: {msg}");
        }
        other => panic!("{what}: expected InvalidInput, got {other:?}"),
    }
}

/// Every length around the boundary is saved or refused as `InvalidInput`, and what is saved
/// reloads: the limit is the same on both sides.
#[test]
fn names_around_the_limit_are_consistent_on_save_and_load() {
    for n in [MAX_NAME - 1, MAX_NAME, MAX_NAME + 1, (1 << 20) - 1, 1 << 20] {
        let m = one_party(&"n".repeat(n));
        let mut store = Store::open_in_memory().unwrap();
        match store.save_model(&m) {
            Ok(_) => {
                assert!(n <= MAX_NAME, "{n}: saved above the limit");
                assert_eq!(store.load_model().unwrap().dict().names(), m.dict().names());
            }
            Err(StoreError::InvalidInput(msg)) => {
                assert!(n > MAX_NAME, "{n}: refused below the limit: {msg}");
                assert!(msg.contains("name") && msg.contains("limit"), "{msg}");
                assert_eq!(store.message_count().unwrap(), 0, "{n}: nothing written");
            }
            Err(e) => panic!("{n}: {e:?}"),
        }
    }
}

#[test]
fn labels_use_the_same_limit() {
    for (n, ok) in [(MAX_NAME, true), (MAX_NAME + 1, false)] {
        let label = "l".repeat(n);
        let mut m = Model::new();
        m.append(&[MessageInput {
            uid: 1,
            labels: &[label.as_str()],
            ..MessageInput::default()
        }]);
        let mut store = Store::open_in_memory().unwrap();
        let saved = store.save_model(&m);
        if ok {
            saved.unwrap();
            assert_eq!(
                store.load_model().unwrap().dict().labels(),
                m.dict().labels()
            );
        } else {
            assert_invalid(saved, "label", "label");
        }
    }
}

/// A label set is a blob of 4 bytes per member and has to fit the row as well.
#[test]
fn label_sets_over_the_row_limit_are_invalid_input() {
    // 262,142 members fit (1,048,568 bytes); one more does not.
    for (members, ok) in [(262_142usize, true), (262_143, false)] {
        let labels: Vec<String> = (0..members).map(|i| format!("{i:x}")).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut m = Model::new();
        m.append(&[MessageInput {
            uid: 1,
            labels: &refs,
            ..MessageInput::default()
        }]);
        let mut store = Store::open_in_memory().unwrap();
        let saved = store.save_model(&m);
        if ok {
            saved.unwrap();
            let back = store.load_model().unwrap();
            assert_eq!(back.dict().label_sets(), m.dict().label_sets());
        } else {
            assert_invalid(saved, "label set", "label set");
            assert_eq!(store.message_count().unwrap(), 0);
        }
    }
}

/// Free text bound by the store for its caller (account, mailbox, special use, meta, trash
/// rule) never reaches SQLite above the limit.
#[test]
fn caller_texts_over_the_limit_are_invalid_input() {
    let limit = (1usize << 20) - 8192;
    let long = "x".repeat(limit + 1);
    let fits = "x".repeat(limit);
    let mut store = Store::open_in_memory().unwrap();

    assert_invalid(store.ensure_account(&long), "account", "email");
    let acc = store.ensure_account(&fits).unwrap();

    assert_invalid(store.ensure_mailbox(acc, &long, 1), "mailbox", "name");
    let mb = store.ensure_mailbox(acc, &fits, 1).unwrap();

    let st = MailboxState {
        special_use: Some("s".repeat(4097)),
        ..MailboxState::default()
    };
    assert_invalid(store.set_mailbox_state(mb, &st), "special use", "special");
    let st = MailboxState {
        uidvalidity: 1,
        special_use: Some("s".repeat(4096)),
        ..MailboxState::default()
    };
    store.set_mailbox_state(mb, &st).unwrap();
    assert_eq!(
        store.mailbox_state(mb).unwrap().special_use,
        Some("s".repeat(4096))
    );

    assert_invalid(store.set_meta("k", &long), "meta value", "meta");
    assert_invalid(store.set_meta(&long, "v"), "meta key", "meta");
    assert_invalid(store.set_meta(&fits, "v"), "meta pair", "meta");
    // Key and value count together.
    let pair = &fits[..limit - 1];
    store.set_meta("k", pair).unwrap();
    assert_eq!(store.meta("k").unwrap().as_deref(), Some(pair));

    // The trash move rule is bounded by its own, smaller limit (64 KiB, spec 07 I38).
    let one = [whosmailing_store::TrashMoveItem {
        mailbox: mb,
        uid: 1,
        gm_msgid: 1,
        size: 1,
    }];
    let rule_limit = whosmailing_store::MAX_RULE_JSON_BYTES;
    assert_invalid(
        store.create_trash_plan(acc, &"x".repeat(rule_limit + 1), &one),
        "rule",
        "rule",
    );
    let batch = store
        .create_trash_plan(acc, &"x".repeat(rule_limit), &one)
        .unwrap();
    store.trash_move_batch_state(batch).unwrap();
}
