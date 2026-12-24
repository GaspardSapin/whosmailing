//! Interning through the public API: `StrPool`, `LabelSets`, `Dictionaries`,
//! plus proptests (ids dense and stable, `get(intern(s)) == s`).

use proptest::prelude::*;
use whosmailing_model::*;

#[test]
fn pool_basics() {
    let mut p = StrPool::with_capacity(8, 64);
    assert_eq!(p.get(0), "");
    assert!(p.is_empty());
    let ids: Vec<u32> = ["b", "a", "b", "日本", "a"]
        .iter()
        .map(|s| p.intern(s))
        .collect();
    assert_eq!(ids, [1, 2, 1, 3, 2]);
    assert!(!p.is_empty());
    assert_eq!(p.len(), 4);
    assert_eq!(p.lookup("日本"), Some(3));
    assert_eq!(p.lookup("c"), None);
    assert_eq!(p.try_get(4), None);
    assert_eq!(p.arena_bytes(), 1 + 1 + "日本".len());
    let collected: Vec<_> = p.iter().map(|(_, s)| s).collect();
    assert_eq!(collected, ["", "b", "a", "日本"]);
}

#[test]
fn label_sets_public_api() {
    let mut d = Dictionaries::new();
    let mut scratch = Vec::new();
    let a = d.intern_label_names(&["Work", "Travel", "\\Inbox"], &mut scratch);
    let b = d.intern_label_names(&["\\INBOX", "Travel", "Work", "Work"], &mut scratch);
    assert_eq!(a, b);
    assert_eq!(d.label_sets().get(a).len(), 3);
    let work = d.labels().lookup("Work").unwrap();
    assert!(d.label_sets().contains(a, work));
    assert_eq!(d.label_sets().lookup(&[]), Some(0));
    let mut ids = vec![work, work];
    let single = d.intern_label_set(&mut ids).unwrap();
    assert_eq!(d.label_sets().get(single), &[work]);
    assert!(d.intern_label_set(&mut vec![42]).is_err());
}

#[test]
fn hosts_link_to_first_domain() {
    let mut d = Dictionaries::new();
    let h = d.intern_host("mail.x.co.uk", "x.co.uk");
    let h2 = d.intern_host("mail.x.co.uk", "co.uk");
    assert_eq!(h, h2);
    assert_eq!(d.domains().get(d.host_domain(h)), "x.co.uk");
    assert_eq!(d.intern_host("", "x.co.uk"), 0);
    assert_eq!(d.host_domain(999), 0);
    assert_eq!(d.addr_domain(999), 0);
}

proptest! {
    #[test]
    fn intern_is_a_bijection(strings in proptest::collection::vec(".{0,12}", 0..200)) {
        let mut p = StrPool::new();
        let ids: Vec<u32> = strings.iter().map(|s| p.intern(s)).collect();
        for (s, &id) in strings.iter().zip(&ids) {
            prop_assert_eq!(p.get(id), s.as_str());
            prop_assert_eq!(p.lookup(s), Some(id));
            prop_assert_eq!(p.intern(s), id);
        }
        let mut distinct: Vec<&String> = strings.iter().filter(|s| !s.is_empty()).collect();
        distinct.sort();
        distinct.dedup();
        prop_assert_eq!(p.len() as usize, distinct.len() + 1);
        prop_assert!(ids.iter().all(|&id| id < p.len()));
    }

    #[test]
    fn label_sets_order_insensitive(mut v in proptest::collection::vec(0u32..20, 0..10), seed in any::<u64>()) {
        let mut s = LabelSets::new();
        let a = s.intern_set(&mut v.clone());
        // Rotate + duplicate the first element.
        if !v.is_empty() {
            let k = (seed as usize) % v.len();
            v.rotate_left(k);
            v.push(v[0]);
        }
        let b = s.intern_set(&mut v);
        prop_assert_eq!(a, b);
        let members = s.get(a);
        prop_assert!(members.windows(2).all(|w| w[0] < w[1]));
    }
}
