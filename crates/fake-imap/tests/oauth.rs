//! The fake OAuth endpoints, spoken by a raw HTTPS client (spec 03 section 11.2).

mod common;

use std::time::{Duration, Instant};

use common::{
    CHALLENGE, REDIRECT, Raw, VERIFIER, auth_query, consent, exchange, form, https, last, xoauth2,
};
use whosmailing_fake_imap::{
    ConnectionInfo, Consent, FakeAccount, FakeConfig, FakeGmail, Fault, TokenFault,
};

const EMAIL: &str = "a@gmail.com";

async fn start() -> FakeGmail {
    FakeGmail::start(FakeConfig::default())
        .await
        .expect("starts")
}

/// A GET to the authorization endpoint with one parameter replaced (`None` removes it).
async fn authorize_with(info: &ConnectionInfo, name: &str, value: Option<&str>) -> common::Reply {
    let mut url = url::Url::parse(&info.auth_url()).expect("url");
    let base = [
        ("response_type", "code"),
        ("client_id", info.client_id.as_str()),
        ("redirect_uri", REDIRECT),
        ("scope", "https://mail.google.com/"),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
        ("state", "abc"),
    ];
    {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in base {
            if k == name {
                if let Some(v) = value {
                    pairs.append_pair(k, v);
                }
            } else {
                pairs.append_pair(k, v);
            }
        }
    }
    https(
        info,
        "GET",
        &format!("{}?{}", url.path(), url.query().unwrap_or_default()),
        None,
    )
    .await
}

#[tokio::test]
async fn authorize_approves_with_code_state_and_scope() {
    let fake = start().await;
    let info = fake.connection_info();
    let reply = https(&info, "GET", &auth_query(&info, "my-state", EMAIL), None).await;
    assert_eq!(reply.status, 302);
    let location = url::Url::parse(reply.header("location").expect("Location")).expect("URL");
    assert_eq!(location.as_str().split('?').next(), Some(REDIRECT));
    let pairs: Vec<(String, String)> = location
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let get = |n: &str| pairs.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    assert!(get("code").is_some_and(|c| c.starts_with("4/fake.")));
    assert_eq!(get("state"), Some("my-state"));
    assert_eq!(get("scope"), Some("https://mail.google.com/"));
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    fake.shutdown().await;
}

#[tokio::test]
async fn authorize_rejects_every_malformed_request_with_400_and_no_redirect() {
    let fake = start().await;
    let info = fake.connection_info();
    let cases: Vec<(&str, Option<&str>)> = vec![
        ("client_id", None),
        ("client_id", Some("someone-else")),
        ("response_type", None),
        ("response_type", Some("token")),
        ("redirect_uri", None),
        ("redirect_uri", Some("http://localhost:1234/callback")),
        ("redirect_uri", Some("http://[::1]:1234/callback")),
        ("redirect_uri", Some("https://127.0.0.1:1234/callback")),
        ("redirect_uri", Some("http://127.0.0.1/callback")),
        ("redirect_uri", Some("http://127.0.0.1:1234/other")),
        ("redirect_uri", Some("http://127.0.0.1:1234/callback?x=1")),
        ("redirect_uri", Some("http://evil.test:1234/callback")),
        ("redirect_uri", Some("http://user@127.0.0.1:1234/callback")),
        ("scope", None),
        ("scope", Some("openid email")),
        ("code_challenge", None),
        ("code_challenge", Some("short")),
        ("code_challenge_method", None),
        ("code_challenge_method", Some("plain")),
        ("code_challenge_method", Some("s256")),
        ("state", None),
        ("state", Some("")),
    ];
    for (name, value) in cases {
        let reply = authorize_with(&info, name, value).await;
        assert_eq!(reply.status, 400, "{name}={value:?}: {reply:?}");
        assert!(reply.header("location").is_none(), "{name}={value:?}");
    }
    // A duplicated security parameter is refused too.
    let target = format!("{}&state=second", auth_query(&info, "first", EMAIL));
    assert_eq!(https(&info, "GET", &target, None).await.status, 400);
    // An oversize state.
    let long = "s".repeat(600);
    assert_eq!(
        authorize_with(&info, "state", Some(&long)).await.status,
        400
    );
    // The mail scope may come with others.
    let ok = authorize_with(&info, "scope", Some("openid https://mail.google.com/")).await;
    assert_eq!(ok.status, 302);
    fake.shutdown().await;
}

#[tokio::test]
async fn consent_modes() {
    let fake = start().await;
    let info = fake.connection_info();
    let target = auth_query(&info, "st", EMAIL);

    fake.set_consent(Consent::Deny);
    let reply = https(&info, "GET", &target, None).await;
    let location = reply.header("location").expect("Location").to_owned();
    assert!(
        location.contains("error=access_denied") && location.contains("state=st"),
        "{location}"
    );
    assert!(!location.contains("code="));

    fake.set_consent(Consent::WrongState);
    let reply = https(&info, "GET", &target, None).await;
    let location = reply.header("location").expect("Location").to_owned();
    assert!(
        location.contains("code=")
            && !location.contains("state=st&")
            && !location.ends_with("state=st"),
        "{location}"
    );

    fake.set_consent(Consent::NeverRedirect);
    let reply = https(&info, "GET", &target, None).await;
    assert_eq!(reply.status, 200);
    assert!(reply.header("location").is_none());
    fake.shutdown().await;
}

#[tokio::test]
async fn code_exchange_verifies_pkce_and_is_single_use() {
    let fake = start().await;
    let info = fake.connection_info();
    let (code, state) = consent(&info, "s1", EMAIL).await;
    assert_eq!(state, "s1");
    let reply = exchange(&info, &code).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let json = reply.json();
    assert_eq!(json["token_type"], "Bearer");
    assert_eq!(json["scope"], "https://mail.google.com/");
    assert_eq!(json["expires_in"], 3599);
    let access = json["access_token"]
        .as_str()
        .expect("access token")
        .to_owned();
    let refresh = json["refresh_token"]
        .as_str()
        .expect("refresh token")
        .to_owned();
    assert!(access.starts_with("ya29.fake.") && refresh.starts_with("1//fake."));

    // The same code a second time is refused.
    let again = exchange(&info, &code).await;
    assert_eq!(again.status, 400);
    assert_eq!(again.json()["error"], "invalid_grant");

    // The access token works on IMAP for the account the consent picked.
    let (mut raw, _) = Raw::connect(&fake).await;
    let reply = raw
        .cmd(
            "A1",
            &format!("AUTHENTICATE XOAUTH2 {}", xoauth2(EMAIL, &access)),
        )
        .await;
    assert!(last(&reply).starts_with("A1 OK"), "{reply:?}");
    fake.assert_read_only();
    fake.shutdown().await;
}

#[tokio::test]
async fn code_exchange_refuses_a_wrong_verifier_redirect_or_client() {
    let fake = start().await;
    let info = fake.connection_info();
    let exchange_with = |code: String, overrides: Vec<(&'static str, String)>| {
        let info = info.clone();
        async move {
            let mut pairs: Vec<(&str, String)> = vec![
                ("grant_type", "authorization_code".to_owned()),
                ("code", code),
                ("code_verifier", VERIFIER.to_owned()),
                ("redirect_uri", REDIRECT.to_owned()),
                ("client_id", info.client_id.clone()),
                ("client_secret", info.client_secret.clone()),
            ];
            for (k, v) in overrides {
                pairs.retain(|(name, _)| *name != k);
                pairs.push((k, v));
            }
            let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            https(&info, "POST", "/token", Some(&form(&borrowed))).await
        }
    };
    let verifier_b = "x".repeat(43);
    type Case = (&'static str, Vec<(&'static str, String)>, u16, &'static str);
    let cases: Vec<Case> = vec![
        (
            "wrong verifier",
            vec![("code_verifier", verifier_b)],
            400,
            "invalid_grant",
        ),
        (
            "wrong redirect",
            vec![("redirect_uri", "http://127.0.0.1:1/callback".into())],
            400,
            "invalid_grant",
        ),
        (
            "wrong secret",
            vec![("client_secret", "nope".into())],
            401,
            "invalid_client",
        ),
        (
            "wrong client id",
            vec![("client_id", "nope".into())],
            401,
            "invalid_client",
        ),
        (
            "no verifier",
            vec![("code_verifier", String::new())],
            400,
            "invalid_grant",
        ),
        (
            "unknown code",
            vec![("code", "4/fake.unknown".into())],
            400,
            "invalid_grant",
        ),
        (
            "bad grant type",
            vec![("grant_type", "password".into())],
            400,
            "unsupported_grant_type",
        ),
    ];
    for (label, overrides, status, error) in cases {
        let (code, _) = consent(&info, "s", EMAIL).await;
        let reply = exchange_with(code, overrides).await;
        assert_eq!(
            (
                reply.status,
                reply.json()["error"].as_str().unwrap_or_default()
            ),
            (status, error),
            "{label}: {reply:?}"
        );
    }
    // A failed attempt burns the code: the right request afterwards fails too.
    let (code, _) = consent(&info, "s", EMAIL).await;
    let bad = exchange_with(code.clone(), vec![("code_verifier", "y".repeat(43))]).await;
    assert_eq!(bad.status, 400);
    assert_eq!(exchange(&info, &code).await.status, 400);
    // A GET on /token is a wrong method.
    assert_eq!(https(&info, "GET", "/token", None).await.status, 405);
    fake.shutdown().await;
}

#[tokio::test]
async fn refresh_and_revoke() {
    let fake = start().await;
    let info = fake.connection_info();
    let (code, _) = consent(&info, "s", EMAIL).await;
    let json = exchange(&info, &code).await.json();
    let refresh = json["refresh_token"].as_str().expect("refresh").to_owned();
    let first_access = json["access_token"].as_str().expect("access").to_owned();

    let refresh_body = |token: &str| {
        form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", token),
            ("client_id", &info.client_id),
            ("client_secret", &info.client_secret),
        ])
    };
    let reply = https(&info, "POST", "/token", Some(&refresh_body(&refresh))).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let body = reply.json();
    assert!(
        body.get("refresh_token").is_none(),
        "Google does not re-issue it"
    );
    let second_access = body["access_token"].as_str().expect("access").to_owned();
    assert_ne!(first_access, second_access);

    // Unknown refresh tokens are invalid_grant.
    let reply = https(&info, "POST", "/token", Some(&refresh_body("1//nope"))).await;
    assert_eq!(
        (reply.status, reply.json()["error"].clone()),
        (400, "invalid_grant".into())
    );

    // Revoking the refresh token kills it and the access tokens that came from it.
    let revoke_body = form(&[("token", &refresh)]);
    let reply = https(&info, "POST", "/revoke", Some(&revoke_body)).await;
    assert_eq!(reply.status, 200);
    let reply = https(&info, "POST", "/revoke", Some(&revoke_body)).await;
    assert_eq!(
        (reply.status, reply.json()["error"].clone()),
        (400, "invalid_token".into())
    );
    let reply = https(&info, "POST", "/token", Some(&refresh_body(&refresh))).await;
    assert_eq!(
        (reply.status, reply.json()["error"].clone()),
        (400, "invalid_grant".into())
    );
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send(&format!(
        "A1 AUTHENTICATE XOAUTH2 {}",
        xoauth2(EMAIL, &second_access)
    ))
    .await;
    assert!(
        raw.line().await.starts_with("+ "),
        "revoked access token must not work"
    );
    assert_eq!(https(&info, "POST", "/revoke", Some("")).await.status, 400);
    fake.shutdown().await;
}

#[tokio::test]
async fn test_helpers_issue_and_revoke_grants() {
    let fake = start().await;
    let info = fake.connection_info();
    let refresh = fake.issue_refresh_token(EMAIL);
    let body = form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &refresh),
        ("client_id", &info.client_id),
        ("client_secret", &info.client_secret),
    ]);
    let ok = https(&info, "POST", "/token", Some(&body)).await;
    assert_eq!(ok.status, 200);
    let access = ok.json()["access_token"]
        .as_str()
        .expect("access")
        .to_owned();

    fake.expire_access_tokens(EMAIL);
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send(&format!(
        "A1 AUTHENTICATE XOAUTH2 {}",
        xoauth2(EMAIL, &access)
    ))
    .await;
    assert!(raw.line().await.starts_with("+ "));
    assert_eq!(
        https(&info, "POST", "/token", Some(&body)).await.status,
        200,
        "refresh token still valid"
    );

    fake.revoke_grants(EMAIL);
    let reply = https(&info, "POST", "/token", Some(&body)).await;
    assert_eq!(reply.json()["error"], "invalid_grant");
    fake.shutdown().await;
}

#[tokio::test]
async fn the_consent_screen_picks_the_configured_account() {
    let fake = FakeGmail::start(FakeConfig {
        consent_account: Some("b@gmail.com".to_owned()),
        ..FakeConfig::default()
            .account(FakeAccount::new("a@gmail.com"))
            .account(FakeAccount::new("b@gmail.com"))
    })
    .await
    .expect("starts");
    let info = fake.connection_info();
    // The user typed a@gmail.com but picked b@gmail.com at Google: the token is b's, so XOAUTH2 for a fails.
    let (code, _) = consent(&info, "s", "a@gmail.com").await;
    let access = exchange(&info, &code).await.json()["access_token"]
        .as_str()
        .expect("access")
        .to_owned();
    let (mut raw, _) = Raw::connect(&fake).await;
    raw.send(&format!(
        "A1 AUTHENTICATE XOAUTH2 {}",
        xoauth2("a@gmail.com", &access)
    ))
    .await;
    assert!(raw.line().await.starts_with("+ "));
    let (mut raw, _) = Raw::connect(&fake).await;
    let reply = raw
        .cmd(
            "A1",
            &format!("AUTHENTICATE XOAUTH2 {}", xoauth2("b@gmail.com", &access)),
        )
        .await;
    assert!(last(&reply).starts_with("A1 OK"));
    fake.shutdown().await;

    // Without the knob, login_hint decides.
    let fake = FakeGmail::start(
        FakeConfig::default()
            .account(FakeAccount::new("a@gmail.com"))
            .account(FakeAccount::new("b@gmail.com")),
    )
    .await
    .expect("starts");
    let info = fake.connection_info();
    let (code, _) = consent(&info, "s", "B@Gmail.com").await;
    let access = exchange(&info, &code).await.json()["access_token"]
        .as_str()
        .expect("access")
        .to_owned();
    let (mut raw, _) = Raw::connect(&fake).await;
    let reply = raw
        .cmd(
            "A1",
            &format!("AUTHENTICATE XOAUTH2 {}", xoauth2("b@gmail.com", &access)),
        )
        .await;
    assert!(last(&reply).starts_with("A1 OK"));
    fake.shutdown().await;
}

#[tokio::test]
async fn sentinel_tokens_and_secret_are_configurable() {
    let fake = FakeGmail::start(
        FakeConfig::default()
            .client("SENTINEL_CLIENT_ID", "SENTINEL_CLIENT_SECRET")
            .fixed_tokens("ya29.SENTINEL_ACCESS", "1//SENTINEL_REFRESH"),
    )
    .await
    .expect("starts");
    let info = fake.connection_info();
    assert_eq!(info.client_secret, "SENTINEL_CLIENT_SECRET");
    let (code, _) = consent(&info, "s", EMAIL).await;
    let json = exchange(&info, &code).await.json();
    assert_eq!(json["access_token"], "ya29.SENTINEL_ACCESS");
    assert_eq!(json["refresh_token"], "1//SENTINEL_REFRESH");
    assert_eq!(fake.issue_access_token(EMAIL), "ya29.SENTINEL_ACCESS");
    fake.shutdown().await;
}

#[tokio::test]
async fn token_ttl_comes_from_the_config_and_the_fault() {
    let fake = FakeGmail::start(FakeConfig::default().token_ttl(Duration::from_secs(120)))
        .await
        .expect("starts");
    let info = fake.connection_info();
    let refresh = fake.issue_refresh_token(EMAIL);
    let body = form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &refresh),
        ("client_id", &info.client_id),
        ("client_secret", &info.client_secret),
    ]);
    assert_eq!(
        https(&info, "POST", "/token", Some(&body)).await.json()["expires_in"],
        120
    );
    fake.set_faults(vec![Fault::TokenExpiresAfter(Duration::from_secs(7))]);
    assert_eq!(
        https(&info, "POST", "/token", Some(&body)).await.json()["expires_in"],
        7
    );
    fake.set_faults(Vec::new());
    assert_eq!(
        https(&info, "POST", "/token", Some(&body)).await.json()["expires_in"],
        120
    );
    fake.shutdown().await;
}

#[tokio::test]
async fn token_endpoint_faults() {
    let fake = start().await;
    let info = fake.connection_info();
    let (code, _) = consent(&info, "s", EMAIL).await;
    let refresh = fake.issue_refresh_token(EMAIL);
    let refresh_body = form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &refresh),
        ("client_id", &info.client_id),
        ("client_secret", &info.client_secret),
    ]);

    fake.set_faults(vec![Fault::Token(TokenFault::Redirect)]);
    let reply = https(&info, "POST", "/token", Some(&refresh_body)).await;
    assert_eq!(reply.status, 301);
    assert!(reply.header("location").is_some());

    fake.set_faults(vec![Fault::Token(TokenFault::HugeBody)]);
    let reply = https(&info, "POST", "/token", Some(&refresh_body)).await;
    assert!(reply.body.len() > 64 * 1024, "{}", reply.body.len());

    fake.set_faults(vec![Fault::Token(TokenFault::MalformedJson)]);
    let reply = https(&info, "POST", "/token", Some(&refresh_body)).await;
    assert_eq!(reply.status, 200);
    assert!(serde_json::from_str::<serde_json::Value>(&reply.body).is_err());

    fake.set_faults(vec![Fault::Token(TokenFault::ErrorEchoesSecret)]);
    let reply = https(&info, "POST", "/token", Some(&refresh_body)).await;
    assert_eq!(reply.status, 400);
    assert!(reply.body.contains(&refresh), "{}", reply.body);

    fake.set_faults(vec![
        Fault::Token(TokenFault::OmitRefreshToken),
        Fault::Token(TokenFault::OmitExpiresIn),
    ]);
    let json = exchange(&info, &code).await.json();
    assert!(json.get("refresh_token").is_none() && json.get("expires_in").is_none());
    assert!(json.get("access_token").is_some());

    fake.set_faults(vec![Fault::Token(TokenFault::OmitScope)]);
    assert!(
        https(&info, "POST", "/token", Some(&refresh_body))
            .await
            .json()
            .get("scope")
            .is_none()
    );
    fake.set_faults(vec![Fault::Token(TokenFault::WrongScope)]);
    let scope = https(&info, "POST", "/token", Some(&refresh_body))
        .await
        .json()["scope"]
        .clone();
    assert_ne!(scope, "https://mail.google.com/");

    fake.set_faults(vec![Fault::Delay(300)]);
    let started = Instant::now();
    assert_eq!(
        https(&info, "POST", "/token", Some(&refresh_body))
            .await
            .status,
        200
    );
    assert!(started.elapsed() >= Duration::from_millis(300));
    fake.shutdown().await;
}

#[tokio::test]
async fn slow_body_fault_drips_the_body() {
    let fake = start().await;
    let info = fake.connection_info();
    let refresh = fake.issue_refresh_token(EMAIL);
    let body = form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &refresh),
        ("client_id", &info.client_id),
        ("client_secret", &info.client_secret),
    ]);
    fake.set_faults(vec![Fault::Token(TokenFault::SlowBody)]);
    // Read only until the first body byte arrives, then stop: the whole body would take over ten seconds.
    let port: u16 = info
        .oauth_base_url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .expect("port");
    let mut stream = common::tls_connect(&info, port).await;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let request = format!(
        "POST /token HTTP/1.1\r\nHost: x\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.expect("write");
    let started = Instant::now();
    let mut seen = Vec::new();
    let mut chunk = [0u8; 256];
    while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.expect("read");
        assert!(n > 0);
        seen.extend_from_slice(&chunk[..n]);
    }
    let n = stream.read(&mut chunk).await.expect("read body");
    assert!((1..20).contains(&n), "body arrives in tiny pieces: {n}");
    assert!(started.elapsed() < Duration::from_secs(5));
    fake.shutdown().await;
}

#[tokio::test]
async fn the_http_log_keeps_names_and_public_values_but_never_secrets() {
    let fake = start().await;
    let info = fake.connection_info();
    let (code, _) = consent(&info, "STATE-VALUE", EMAIL).await;
    let json = exchange(&info, &code).await.json();
    let refresh = json["refresh_token"].as_str().expect("refresh").to_owned();
    let access = json["access_token"].as_str().expect("access").to_owned();
    https(
        &info,
        "POST",
        "/revoke",
        Some(&form(&[("token", &refresh)])),
    )
    .await;

    let log = fake.http_requests();
    assert_eq!(log.len(), 3);
    assert_eq!(
        (log[0].method.as_str(), log[0].path.as_str(), log[0].status),
        ("GET", "/o/oauth2/v2/auth", 302)
    );
    assert_eq!(log[0].value("code_challenge_method"), Some("S256"));
    assert_eq!(log[0].value("scope"), Some("https://mail.google.com/"));
    assert_eq!(log[0].value("redirect_uri"), Some(REDIRECT));
    assert_eq!(log[0].value("login_hint"), Some(EMAIL));
    assert!(log[0].has_param("state") && log[0].value("state").is_none());
    assert_eq!((log[1].path.as_str(), log[1].status), ("/token", 200));
    assert_eq!(log[1].value("grant_type"), Some("authorization_code"));
    for name in ["code", "code_verifier", "client_secret"] {
        assert!(log[1].has_param(name), "{name}");
    }
    assert_eq!(log[2].path, "/revoke");
    let dump = format!("{log:?}");
    for secret in [
        code.as_str(),
        VERIFIER,
        refresh.as_str(),
        access.as_str(),
        "fake-client-secret",
        "STATE-VALUE",
    ] {
        assert!(!dump.contains(secret), "the HTTP log leaks {secret}");
    }
    fake.shutdown().await;
}
