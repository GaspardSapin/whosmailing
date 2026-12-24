//! Property tests (spec 02-ui.md section 13.5): `text` and `dispatch`.

use std::sync::OnceLock;

use proptest::prelude::*;
use serde_json::Value;
use whosmailing_bridge::text::{ELLIPSIS, REPLACEMENT, clip, sanitize_text};
use whosmailing_bridge::{InitConfig, InitSource, Mode, Session, dispatch};
use whosmailing_headers::is_invisible_or_control;

fn session() -> &'static Session {
    static S: OnceLock<Session> = OnceLock::new();
    S.get_or_init(|| {
        let cfg = InitConfig {
            source: InitSource::Contract,
            demo_count: None,
            demo_seed: None,
        };
        Session::from_config(&cfg, Mode::Wasm).expect("contract session")
    })
}

proptest! {
    #[test]
    fn sanitized_text_has_no_invisible_char(s in any::<String>()) {
        let out = sanitize_text(&s);
        prop_assert!(!out.chars().any(is_invisible_or_control));
        prop_assert_eq!(out.chars().count(), s.chars().count());
        // Idempotent.
        prop_assert_eq!(sanitize_text(&out), out);
    }

    #[test]
    fn replacement_marks_exactly_the_invisible_chars(s in any::<String>()) {
        let out = sanitize_text(&s);
        for (a, b) in s.chars().zip(out.chars()) {
            if is_invisible_or_control(a) {
                prop_assert_eq!(b, REPLACEMENT);
            } else {
                prop_assert_eq!(b, a);
            }
        }
    }

    #[test]
    fn clip_never_exceeds_the_bound_and_never_splits_a_char(s in any::<String>(), max in 0usize..300) {
        let out = clip(&s, max);
        prop_assert!(out.chars().count() <= max);
        if s.chars().count() <= max {
            prop_assert_eq!(&out, &s);
        } else if max > 0 {
            prop_assert!(out.ends_with(ELLIPSIS));
            prop_assert_eq!(out.chars().last(), Some(ELLIPSIS));
            let kept: String = out.chars().take(max - 1).collect();
            prop_assert!(s.starts_with(&kept));
        }
    }

    #[test]
    fn dispatch_survives_arbitrary_text(op in prop::sample::select(vec!["queryLevel", "nodeDetail", "init", "", "x"]), payload in any::<String>()) {
        for s in [Some(session()), None] {
            let out = dispatch(s, op, &payload);
            let v: Value = serde_json::from_str(&out).expect("envelope is JSON");
            if let Some(code) = v.get("error").and_then(|e| e["code"].as_str()) {
                prop_assert!(code == "badRequest" || code == "notInitialized", "{}", out);
            } else {
                prop_assert!(v.get("ok").is_some());
            }
        }
    }

    #[test]
    fn dispatch_survives_mutated_valid_queries(
        pos in 0usize..400,
        byte in any::<u8>(),
        cut in 0usize..400,
        op_detail in any::<bool>(),
    ) {
        let valid = r#"{"surface":"size","box":"all","read":"all","sources":[],"groupBy":["domain","sender","message"],"path":[{"axis":"domain","key":1}],"search":"a","limit":50,"sort":"surface","descending":true,"generation":0}"#;
        let mut bytes = valid.as_bytes().to_vec();
        let at = pos % bytes.len();
        bytes[at] = byte;
        bytes.truncate(bytes.len() - (cut % 20));
        let payload = String::from_utf8_lossy(&bytes).into_owned();
        let op = if op_detail { "nodeDetail" } else { "queryLevel" };
        let out = dispatch(Some(session()), op, &payload);
        let v: Value = serde_json::from_str(&out).expect("envelope is JSON");
        prop_assert!(v.get("ok").is_some() || v.get("error").is_some());
    }

    #[test]
    fn dispatch_survives_arbitrary_valid_shaped_queries(
        limit in any::<u32>(),
        key in any::<u32>(),
        generation in prop::option::of(any::<u64>()),
        axes in prop::collection::vec(0usize..6, 0..5),
        path_axes in prop::collection::vec(0usize..6, 0..5),
        search in prop::option::of(any::<String>()),
        sources in prop::collection::vec(any::<u16>(), 0..4),
    ) {
        const AX: [&str; 6] = ["domain", "sender", "message", "year", "label", "subdomain"];
        let q = serde_json::json!({
            "surface": "count", "box": "sent", "read": "unread", "sources": sources,
            "groupBy": axes.iter().map(|&i| AX[i]).collect::<Vec<_>>(),
            "path": path_axes.iter().map(|&i| serde_json::json!({"axis": AX[i], "key": key})).collect::<Vec<_>>(),
            "search": search, "limit": limit, "sort": "lastDate", "descending": false,
            "generation": generation,
        });
        let text = q.to_string();
        let out = dispatch(Some(session()), "queryLevel", &text);
        let v: Value = serde_json::from_str(&out).expect("envelope is JSON");
        if let Some(ok) = v.get("ok") {
            prop_assert!(ok["nodes"].as_array().unwrap().len() <= 500);
        }
        let detail = serde_json::json!({"query": q, "node": {"axis": "domain", "key": key}}).to_string();
        let out = dispatch(Some(session()), "nodeDetail", &detail);
        prop_assert!(serde_json::from_str::<Value>(&out).is_ok());
    }
}
