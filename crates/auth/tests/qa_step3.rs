//! QA step 3, auth: `AccountEmail` (boundaries, differential oracle, proptest), parameter injection through the
//! login hint, the loopback listener under split and oversize requests, the access-token lifetime rules, the
//! revocation of odd tokens, the client configuration corner cases. Written from spec 03 sections 5.1 to 5.4.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{EMAIL, Fixture, PATIENCE, account, get, loopback_port, query_param, raw};
use proptest::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use whosmailing_auth::{
    AccountEmail, AuthError, ClientSource, ConfigProblem, CredentialStore, EmailError, MemoryStore,
    OAuthClient,
};
use whosmailing_fake_imap::{FakeAccount, FakeConfig};
use whosmailing_net::Secret;

// --- AccountEmail ----------------------------------------------------------------------------------------

#[test]
fn local_part_label_and_total_length_boundaries() {
    let ok = |s: &str| AccountEmail::parse(s);
    let local64 = "l".repeat(64);
    let label63 = "d".repeat(63);
    assert!(ok(&format!("{local64}@example.com")).is_ok());
    assert_eq!(
        ok(&format!("{}@example.com", "l".repeat(65))),
        Err(EmailError::BadLocalPart)
    );
    assert!(ok(&format!("a@{label63}.com")).is_ok());
    assert_eq!(
        ok(&format!("a@{}.com", "d".repeat(64))),
        Err(EmailError::BadDomain)
    );
    // 254 bytes in all, inclusive: 64 + 1 + 63 + 1 + 63 + 1 + 57 + 4.
    let at_254 = format!("{local64}@{label63}.{label63}.{}.com", "e".repeat(57));
    assert_eq!(at_254.len(), 254);
    assert!(ok(&at_254).is_ok());
    assert_eq!(ok(&format!("{at_254}x")), Err(EmailError::TooLong));
    // Surrounding white space does not count toward the cap.
    assert!(ok(&format!("  {at_254}\t\r\n ")).is_ok());
}

#[test]
fn canonical_form_is_lowercase_trimmed_and_idempotent() {
    for (typed, canonical) in [
        ("A@GMAIL.COM", "a@gmail.com"),
        ("  Me.You+Tag@Gmail.Com \n", "me.you+tag@gmail.com"),
        ("a!#$%&'*+/=?^_`{|}~-b@x.io", "a!#$%&'*+/=?^_`{|}~-b@x.io"),
    ] {
        let first = AccountEmail::parse(typed).unwrap();
        assert_eq!(first.as_str(), canonical);
        assert_eq!(AccountEmail::parse(first.as_str()).unwrap(), first);
        assert_eq!(first.to_string(), canonical);
    }
}

#[test]
fn hostile_addresses_are_refused_with_a_typed_error_that_never_repeats_the_input() {
    let cases = [
        "",
        " ",
        "a",
        "@",
        "a@",
        "@b.com",
        "a@b",
        "a@@b.com",
        "a@b@c.com",
        "a b@gmail.com",
        "a@gmail.com\r\nBCC: x@y.com",
        "a@gmail.com\0",
        "a\u{1}@gmail.com",
        "a@gmail.com\u{7f}",
        "\u{e9}@gmail.com",
        "a@g\u{e4}il.com",
        "a@gmail.com\u{202e}",
        "a@gmail.com\u{200b}",
        "\u{ff21}@gmail.com",
        "a@\u{ff47}mail.com",
        "a..b@gmail.com",
        ".a@gmail.com",
        "a.@gmail.com",
        "a@-g.com",
        "a@g-.com",
        "a@g..com",
        "a@.com",
        "a@gmail.com.",
        "a@1.2.3.4",
        "a@[1.2.3.4]",
        "a@[ipv6:::1]",
        "\"a\"@gmail.com",
        "<a@gmail.com>",
        "a@gmail.com,b@gmail.com",
        "a@gmail.com;b@gmail.com",
        "a(c)@gmail.com",
        "a\\b@gmail.com",
        "a\"b@gmail.com",
        "a:b@gmail.com",
        "a@gm_ail.com",
    ];
    for text in cases {
        let err = AccountEmail::parse(text).expect_err(&format!("{text:?} must be refused"));
        let shown = err.to_string();
        assert!(
            text.len() < 3 || !shown.contains(text),
            "{shown:?} repeats {text:?}"
        );
    }
}

/// An independent reference written from the spec grammar only (spec 03 section 5.2: trim, ASCII, lowercase,
/// at most 254 bytes, one `@`, local 1..=64 of the atext set, domain of LDH labels 1..=63 with at least one dot).
/// The implementation is allowed to be STRICTER (dots, hyphens, numeric TLD) but never looser.
fn spec_accepts(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.len() > 254 || !t.is_ascii() || t.bytes().any(|b| !b.is_ascii_graphic()) {
        return false;
    }
    let t = t.to_ascii_lowercase();
    let Some((local, domain)) = t.split_once('@') else {
        return false;
    };
    if domain.contains('@') {
        return false;
    }
    let local_ok = (1..=64).contains(&local.len())
        && local.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || ".!#$%&'*+/=?^_`{|}~-".contains(c)
        });
    let labels: Vec<&str> = domain.split('.').collect();
    let domain_ok = labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    local_ok && domain_ok
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn parse_never_panics_and_is_never_looser_than_the_spec(s in "\\PC{0,300}") {
        if let Ok(email) = AccountEmail::parse(&s) {
            prop_assert!(spec_accepts(&s), "accepted what the spec refuses: {s:?}");
            prop_assert!(email.as_str().len() <= 254);
            prop_assert!(email.as_str().bytes().all(|b| b.is_ascii_graphic() && !b.is_ascii_uppercase()));
            prop_assert_eq!(email.as_str().matches('@').count(), 1);
            prop_assert_eq!(AccountEmail::parse(email.as_str()).unwrap(), email);
        }
    }

    #[test]
    fn address_shaped_noise_is_refused_exactly_when_the_spec_says_so_or_stricter(
        local in "[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~ \"\\\\()<>,;:@-]{0,70}",
        domain in "[a-zA-Z0-9.\\-_\\[\\]]{0,70}",
    ) {
        let s = format!("{local}@{domain}");
        let got = AccountEmail::parse(&s);
        if got.is_ok() {
            prop_assert!(spec_accepts(&s), "{s:?}");
        }
        if !spec_accepts(&s) {
            prop_assert!(got.is_err(), "{s:?}");
        }
    }
}

// --- the login hint cannot inject OAuth parameters --------------------------------------------------------

#[tokio::test]
async fn the_login_hint_is_percent_encoded_and_cannot_add_or_replace_a_parameter() {
    let fixture = Fixture::start().await;
    for hostile in [
        "x&state=evil@gmail.com",
        "x&redirect_uri=evil/cb@gmail.com",
        "x&scope=all/mail@gmail.com",
        "a+b@gmail.com",
        "a%41@gmail.com",
        "a%26b@gmail.com",
        "a#b@gmail.com",
        "a=b@gmail.com",
        "a?b@gmail.com",
        "a'b@gmail.com",
        "a/b@gmail.com",
        "a|b@gmail.com",
    ] {
        let email = account(hostile);
        let pending = fixture.flow().begin(&email).await.expect("begin");
        let url = pending.auth_url();
        for name in [
            "state",
            "redirect_uri",
            "scope",
            "client_id",
            "code_challenge",
            "response_type",
            "login_hint",
            "prompt",
            "access_type",
        ] {
            assert_eq!(
                url.query_pairs().filter(|(k, _)| k == name).count(),
                1,
                "{hostile:?}: {name} appears once"
            );
        }
        assert_eq!(
            query_param(url, "login_hint").unwrap(),
            email.as_str(),
            "{hostile:?}"
        );
        assert_eq!(
            query_param(url, "redirect_uri").unwrap(),
            format!("http://127.0.0.1:{}/callback", loopback_port(url))
        );
        assert_eq!(
            query_param(url, "scope").unwrap(),
            "https://mail.google.com/"
        );
        assert!(url.fragment().is_none(), "{hostile:?}: no fragment");
    }
    fixture.shutdown().await;
}

// --- loopback listener ------------------------------------------------------------------------------------

async fn pending_with_default_deadlines(
    fixture: &Fixture,
) -> (whosmailing_auth::PendingLogin, u16, url::Url) {
    let pending = fixture.flow().begin(&account(EMAIL)).await.expect("begin");
    let url = pending.auth_url().clone();
    (pending, loopback_port(&url), url)
}

#[tokio::test]
async fn a_valid_callback_written_one_byte_at_a_time_is_served() {
    let fixture = Fixture::start().await;
    let (pending, port, url) = pending_with_default_deadlines(&fixture).await;
    let task =
        tokio::spawn(async move { pending.complete(PATIENCE, &CancellationToken::new()).await });
    let callback = common::consent_redirect(&fixture.endpoints, &url).await;
    let target = format!("{}?{}", callback.path(), callback.query().unwrap());
    let request = get(port, &target);
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream.set_nodelay(true).unwrap();
    for byte in request.as_bytes() {
        stream.write_all(std::slice::from_ref(byte)).await.unwrap();
        stream.flush().await.unwrap();
    }
    let mut reply = Vec::new();
    let _ = tokio::time::timeout(PATIENCE, stream.read_to_end(&mut reply)).await;
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
    let grant = task.await.unwrap().expect("a grant");
    assert!(!grant.refresh_token.is_empty());
    fixture.shutdown().await;
}

#[tokio::test]
async fn pipelined_garbage_after_a_valid_callback_does_not_matter() {
    let fixture = Fixture::start().await;
    let (pending, port, url) = pending_with_default_deadlines(&fixture).await;
    let task =
        tokio::spawn(async move { pending.complete(PATIENCE, &CancellationToken::new()).await });
    let callback = common::consent_redirect(&fixture.endpoints, &url).await;
    let target = format!("{}?{}", callback.path(), callback.query().unwrap());
    let request = format!(
        "{}GET /callback?state=bad HTTP/1.1\r\n\r\n\x00\x01\x02",
        get(port, &target)
    );
    let reply = raw(port, &request).await;
    assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
    task.await.unwrap().expect("a grant");
    fixture.shutdown().await;
}

/// A bad-state request whose head is exactly `total` bytes long.
fn bad_request_of(port: u16, total: usize) -> String {
    let head = format!("GET /callback?state=wrong&pad= HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    assert!(total >= head.len());
    let pad = "p".repeat(total - head.len());
    let request =
        format!("GET /callback?state=wrong&pad={pad} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    assert_eq!(request.len(), total);
    request
}

#[tokio::test]
async fn the_request_cap_is_8_kib_inclusive() {
    let fixture = Fixture::start().await;
    let (pending, port, _url) = pending_with_default_deadlines(&fixture).await;
    let task =
        tokio::spawn(async move { pending.complete(PATIENCE, &CancellationToken::new()).await });
    let at_cap = raw(port, &bad_request_of(port, 8192)).await;
    assert!(
        at_cap.starts_with("HTTP/1.1 400"),
        "8192 bytes are read: {at_cap:?}"
    );
    let over = raw(port, &bad_request_of(port, 8193)).await;
    assert!(
        over.is_empty(),
        "8193 bytes are closed without an answer: {over:?}"
    );
    assert!(!task.is_finished(), "neither ends the flow");
    task.abort();
    fixture.shutdown().await;
}

#[tokio::test]
async fn twenty_bad_requests_then_the_real_redirect_still_logs_in() {
    let fixture = Fixture::start().await;
    let (pending, port, url) = pending_with_default_deadlines(&fixture).await;
    let task =
        tokio::spawn(async move { pending.complete(PATIENCE, &CancellationToken::new()).await });
    for i in 0..20 {
        let reply = raw(port, &get(port, &format!("/callback?state=wrong{i}"))).await;
        assert!(reply.starts_with("HTTP/1.1 400"), "{reply}");
    }
    assert!(!task.is_finished());
    let callback = common::consent_redirect(&fixture.endpoints, &url).await;
    let target = format!("{}?{}", callback.path(), callback.query().unwrap());
    let reply = raw(port, &get(port, &target)).await;
    assert!(reply.starts_with("HTTP/1.1 303"), "{reply}");
    task.await
        .unwrap()
        .expect("the 20 refusals did not end the flow");
    fixture.shutdown().await;
}

#[tokio::test]
async fn host_header_variants() {
    let fixture = Fixture::start().await;
    let (pending, port, _url) = pending_with_default_deadlines(&fixture).await;
    let task =
        tokio::spawn(async move { pending.complete(PATIENCE, &CancellationToken::new()).await });
    // Every one of these must be refused (400), none may end the flow.
    for host_lines in [
        format!("Host: 127.0.0.1:{port}\r\nHost: 127.0.0.1:{port}\r\n"),
        format!("Host: 127.0.0.1:{port}, evil.example\r\n"),
        format!("Host: 127.0.0.1:{port}.\r\n"),
        format!("Host: 127.0.0.1:{port}@evil.example\r\n"),
        "Host: evil.example\r\n".to_owned(),
        format!("Host: localhost:{port}\r\n"),
        format!("Host: [::1]:{port}\r\n"),
        format!("Host: 0.0.0.0:{port}\r\n"),
        format!("Host: 127.1:{port}\r\n"),
        format!("Host: 2130706433:{port}\r\n"),
        format!("X-Host: 127.0.0.1:{port}\r\n"),
        String::new(),
    ] {
        let request = format!("GET /callback?state=x HTTP/1.1\r\n{host_lines}\r\n");
        let reply = raw(port, &request).await;
        assert!(
            reply.starts_with("HTTP/1.1 400"),
            "{host_lines:?} -> {reply:?}"
        );
    }
    // Absolute-form request target and other path tricks are 404, never a callback.
    for target in [
        format!("http://127.0.0.1:{port}/callback?state=x"),
        "//callback?state=x".to_owned(),
        "/callback%2e?state=x".to_owned(),
        "/%63allback?state=x".to_owned(),
        "/callback;x=1?state=x".to_owned(),
        "/callback/..//callback?state=x".to_owned(),
    ] {
        let reply = raw(port, &get(port, &target)).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{target:?} -> {reply:?}");
    }
    assert!(!task.is_finished());
    task.abort();
    fixture.shutdown().await;
}

#[tokio::test]
async fn a_head_with_bare_line_feeds_never_completes_and_never_ends_the_flow() {
    let fixture = Fixture::start().await;
    let pending = fixture
        .flow()
        .begin(&account(EMAIL))
        .await
        .expect("begin")
        .with_loopback_timeouts(Duration::from_millis(400), Duration::from_secs(1));
    let port = loopback_port(pending.auth_url());
    let task =
        tokio::spawn(async move { pending.complete(PATIENCE, &CancellationToken::new()).await });
    let request = format!("GET /callback?state=x HTTP/1.1\nHost: 127.0.0.1:{port}\n\n");
    let reply = raw(port, &request).await;
    assert!(
        reply.is_empty() || reply.starts_with("HTTP/1.1 400"),
        "{reply:?}"
    );
    assert!(!task.is_finished());
    task.abort();
    fixture.shutdown().await;
}

// --- access-token lifetime ---------------------------------------------------------------------------------

fn token_posts(fixture: &Fixture) -> usize {
    fixture
        .fake
        .http_requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path.ends_with("/token"))
        .count()
}

async fn fixture_with_ttl(ttl: Duration) -> Fixture {
    Fixture::with(
        FakeConfig::default()
            .account(FakeAccount::new(EMAIL))
            .token_ttl(ttl),
    )
    .await
}

#[tokio::test]
async fn a_token_that_lives_just_over_the_margin_is_cached_and_just_under_is_not() {
    let long = fixture_with_ttl(Duration::from_secs(150)).await;
    let (provider, _store, _refresh) = long.provider_with_refresh_token();
    let me = account(EMAIL);
    provider.access_token(&me).await.unwrap();
    provider.access_token(&me).await.unwrap();
    assert_eq!(token_posts(&long), 1, "150 s with a 120 s margin: cached");
    long.shutdown().await;

    let short = fixture_with_ttl(Duration::from_secs(100)).await;
    let (provider, _store, _refresh) = short.provider_with_refresh_token();
    provider.access_token(&me).await.unwrap();
    provider.access_token(&me).await.unwrap();
    provider.access_token(&me).await.unwrap();
    assert_eq!(
        token_posts(&short),
        3,
        "100 s is inside the margin: refreshed each time"
    );
    short.shutdown().await;
}

#[tokio::test]
async fn expires_in_zero_means_five_minutes_and_huge_values_are_clamped_to_a_day() {
    let me = account(EMAIL);
    let zero = fixture_with_ttl(Duration::ZERO).await;
    let (provider, _s, _r) = zero.provider_with_refresh_token();
    let token = provider.access_token(&me).await.unwrap();
    let left = token.expires_at.saturating_duration_since(Instant::now());
    assert!(
        left > Duration::from_secs(290) && left <= Duration::from_secs(300),
        "expires_in 0 is treated as 300 s, got {left:?}"
    );
    zero.shutdown().await;

    let huge = fixture_with_ttl(Duration::from_secs(10 * 365 * 86_400)).await;
    let (provider, _s, _r) = huge.provider_with_refresh_token();
    let token = provider.access_token(&me).await.unwrap();
    let left = token.expires_at.saturating_duration_since(Instant::now());
    assert!(
        left <= Duration::from_secs(86_400),
        "clamped to 86,400 s, got {left:?}"
    );
    assert!(left > Duration::from_secs(86_000));
    huge.shutdown().await;

    let max = fixture_with_ttl(Duration::from_secs(u64::from(u32::MAX))).await;
    let (provider, _s, _r) = max.provider_with_refresh_token();
    let token = provider.access_token(&me).await.unwrap();
    assert!(
        token.expires_at.saturating_duration_since(Instant::now()) <= Duration::from_secs(86_400)
    );
    max.shutdown().await;
}

#[tokio::test]
async fn concurrent_callers_of_two_accounts_do_not_block_each_other_or_mix_tokens() {
    let fixture = Fixture::with(
        FakeConfig::default()
            .account(FakeAccount::new(EMAIL))
            .account(FakeAccount::new("b@gmail.com")),
    )
    .await;
    let store = Arc::new(MemoryStore::new());
    for who in [EMAIL, "b@gmail.com"] {
        store
            .set(
                &account(who),
                &Secret::new(fixture.fake.issue_refresh_token(who)),
            )
            .unwrap();
    }
    let provider = Arc::new(fixture.provider(Arc::clone(&store) as Arc<dyn CredentialStore>));
    let mut tasks = Vec::new();
    for i in 0..20 {
        let provider = Arc::clone(&provider);
        let who = if i % 2 == 0 { EMAIL } else { "b@gmail.com" };
        tasks.push(tokio::spawn(async move {
            (who, provider.access_token(&account(who)).await.unwrap())
        }));
    }
    let mut seen: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    for task in tasks {
        let (who, token) = task.await.unwrap();
        let text = token.secret.expose().to_owned();
        if let Some(previous) = seen.insert(who, text.clone()) {
            assert_eq!(previous, text, "{who}: one cached token per account");
        }
    }
    assert_ne!(seen[EMAIL], seen["b@gmail.com"]);
    assert_eq!(token_posts(&fixture), 2, "one refresh per account");
    fixture.shutdown().await;
}

// --- revocation of odd tokens -----------------------------------------------------------------------------

#[tokio::test]
async fn odd_refresh_tokens_are_form_encoded_on_revocation_and_never_break_the_request() {
    let fixture = Fixture::start().await;
    let (provider, _store, _refresh) = fixture.provider_with_refresh_token();
    for odd in [
        "a&token=b".to_owned(),
        "a=b&c=d".to_owned(),
        "with space".to_owned(),
        "line\r\nbreak".to_owned(),
        "\u{e9}\u{4e2d}\u{1F4EC}".to_owned(),
        "%00%0d%0a".to_owned(),
        "x".repeat(4000),
        concat!("1/", "/0").to_owned(),
    ] {
        let outcome = provider.revoke(&Secret::new(odd.clone())).await;
        match outcome {
            Ok(_) => {}
            Err(AuthError::TokenExchange(_)) | Err(AuthError::Network(_)) => {}
            Err(other) => panic!("{odd:?}: unexpected {other:?}"),
        }
        let shown = format!("{outcome:?}");
        assert!(!shown.contains(odd.as_str()) || odd.len() < 4, "{shown}");
    }
    // Every request reached the revocation endpoint exactly once and only there.
    let revokes: Vec<_> = fixture
        .fake
        .http_requests()
        .into_iter()
        .filter(|r| r.path.ends_with("/revoke"))
        .collect();
    assert_eq!(revokes.len(), 8);
    assert!(revokes.iter().all(|r| r.method == "POST"));
    fixture.shutdown().await;
}

// --- client configuration ---------------------------------------------------------------------------------

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |name| {
        owned
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }
}

fn problem(result: Result<(OAuthClient, ClientSource), AuthError>) -> ConfigProblem {
    match result {
        Err(AuthError::NotConfigured(p)) => p,
        other => panic!(
            "expected NotConfigured, got {:?}",
            other.map(|(c, s)| (c.id, s))
        ),
    }
}

#[test]
fn a_utf8_bom_in_the_file_is_not_a_panic_and_names_a_problem() {
    // Windows editors still write one. Whether it is accepted or refused, it must be a typed answer.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oauth-client.json");
    std::fs::write(
        &path,
        b"\xEF\xBB\xBF{\"client_id\":\"id\",\"client_secret\":\"s\"}",
    )
    .unwrap();
    match OAuthClient::resolve(&env_of(&[]), Some(&path)) {
        Ok((client, _)) => assert_eq!(client.id, "id"),
        Err(AuthError::NotConfigured(ConfigProblem::Malformed)) => {}
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn an_environment_value_that_is_only_white_space_is_refused_not_a_fallback_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oauth-client.json");
    std::fs::write(
        &path,
        r#"{"client_id":"fileid","client_secret":"filesecret"}"#,
    )
    .unwrap();
    for (id, secret) in [(" ", "s"), ("i", " "), ("i\n", "s"), ("\t", "\t")] {
        let env = env_of(&[
            ("WHOSMAILING_GOOGLE_CLIENT_ID", id),
            ("WHOSMAILING_GOOGLE_CLIENT_SECRET", secret),
        ]);
        match OAuthClient::resolve(&env, Some(&path)) {
            Err(AuthError::NotConfigured(_)) => {}
            Ok((client, source)) => {
                panic!(
                    "fell back or accepted {id:?}/{secret:?}: {} {source:?}",
                    client.id
                )
            }
            Err(other) => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_file_with_both_a_web_and_an_installed_section_never_yields_the_web_client() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oauth-client.json");
    std::fs::write(
        &path,
        r#"{"web":{"client_id":"webid","client_secret":"websecret"},
            "installed":{"client_id":"insid","client_secret":"inssecret"}}"#,
    )
    .unwrap();
    match OAuthClient::resolve(&env_of(&[]), Some(&path)) {
        Ok((client, _)) => assert_eq!(client.id, "insid"),
        Err(AuthError::NotConfigured(
            ConfigProblem::WrongClientType | ConfigProblem::Malformed,
        )) => {}
        Err(other) => panic!("{other:?}"),
    }
    // A flat shape next to an installed one: also never the web client, whichever wins.
    std::fs::write(
        &path,
        r#"{"client_id":"flatid","client_secret":"flatsecret","web":{"client_id":"w","client_secret":"w"}}"#,
    )
    .unwrap();
    if let Ok((client, _)) = OAuthClient::resolve(&env_of(&[]), Some(&path)) {
        assert_ne!(client.id, "w");
    }
}

#[test]
fn a_missing_file_and_an_unreadable_path_are_missing_not_an_io_panic() {
    let dir = tempfile::tempdir().unwrap();
    let none = dir.path().join("does-not-exist.json");
    assert_eq!(
        problem(OAuthClient::resolve(&env_of(&[]), Some(&none))),
        ConfigProblem::Missing
    );
    let nul = std::path::Path::new("bad\0name.json");
    let result = OAuthClient::resolve(&env_of(&[]), Some(nul));
    assert!(matches!(result, Err(AuthError::NotConfigured(_))));
}
