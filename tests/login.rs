//! The login flows against a scripted mock of each Auth0 step.
//!
//! Every value here is synthetic: no real client id, account or token.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use spinstack::auth::{AuthConfig, Authenticator};
use spinstack::{Error, TokenSet};
use url::Url;
use wiremock::matchers::{body_partial_json, body_string_contains, header, method, path};
use wiremock::{Mock, MockBuilder, MockServer, Request, ResponseTemplate};

const CLIENT_ID: &str = "test-client-id";
const USER_AGENT: &str = "spinstack-tests/1.0";
const REDIRECT: &str = "https://app.example.test/callback";
const USERNAME: &str = "rider@example.test";
const PASSWORD: &str = "synthetic-password";

fn authenticator(server: &MockServer) -> Authenticator {
    let config = AuthConfig::new(CLIENT_ID, USER_AGENT)
        .with_auth_base(Url::parse(&server.uri()).unwrap())
        .with_redirect_uri(Url::parse(REDIRECT).unwrap());
    Authenticator::new(config).unwrap()
}

fn token_response(refresh: Option<&str>) -> ResponseTemplate {
    let mut body = json!({
        "access_token": "synthetic-access",
        "expires_in": 172_800,
        "token_type": "Bearer",
        "id_token": "synthetic-id-token",
    });
    if let Some(refresh) = refresh {
        body["refresh_token"] = json!(refresh);
    }
    ResponseTemplate::new(200).set_body_json(body)
}

/// Steps 1 and 2's shared start: `/authorize` redirects to the login page,
/// setting the `_csrf` cookie and Auth0's own state.
async fn mount_authorize(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/authorize"))
        .and(header("user-agent", USER_AGENT))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/login?state=auth0-state&client=x")
                .insert_header("set-cookie", "_csrf=csrf-123; Path=/; HttpOnly"),
        )
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>login page</html>"))
        .expect(1)
        .mount(server)
        .await;
}

fn credentials_matcher() -> MockBuilder {
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .and(header("cookie", "_csrf=csrf-123"))
        .and(body_partial_json(json!({
            "client_id": CLIENT_ID,
            "_csrf": "csrf-123",
            "state": "auth0-state",
            "username": USERNAME,
            "password": PASSWORD,
            "redirect_uri": REDIRECT,
            "code_challenge_method": "S256",
        })))
}

async fn mount_token_exchange(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(json!({
            "grant_type": "authorization_code",
            "client_id": CLIENT_ID,
            "code": "code-xyz",
            "redirect_uri": REDIRECT,
        })))
        .respond_with(token_response(Some("synthetic-refresh")))
        .expect(1)
        .mount(server)
        .await;
}

fn password() -> SecretString {
    SecretString::from(PASSWORD)
}

/// The query parameter `name` of `url`.
fn query(url: &Url, name: &str) -> String {
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map_or_else(|| panic!("no {name} in {url}"), |(_, v)| v.into_owned())
}

/// The PKCE verifier sent to `/oauth/token` hashes to `challenge`, the one
/// sent to `/authorize`: proof the two ends of the login belong together.
fn assert_pkce_matches(challenge: &str, requests: &[Request]) {
    let exchange = requests
        .iter()
        .find(|r| r.url.path() == "/oauth/token")
        .expect("token request");
    let body: Value = serde_json::from_slice(&exchange.body).unwrap();
    let verifier = body["code_verifier"].as_str().expect("code_verifier");
    assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)), challenge);
}

fn assert_fresh_tokens(tokens: &TokenSet) {
    assert_eq!(tokens.access_token.expose_secret(), "synthetic-access");
    assert_eq!(
        tokens
            .refresh_token
            .as_ref()
            .map(secrecy::ExposeSecret::expose_secret),
        Some("synthetic-refresh")
    );
    // expires_in was 48 hours.
    let left = tokens.expires_at.duration_since(Timestamp::now());
    assert!(left.as_hours() >= 47, "{left:?}");
}

#[tokio::test]
async fn password_login_via_redirects() {
    let server = MockServer::start().await;
    mount_authorize(&server).await;
    credentials_matcher()
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/authorize/resume?state=r")
                .insert_header("set-cookie", "auth0=session-1; Path=/; Secure"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/authorize/resume"))
        // Cookies from every earlier step come back to Auth0.
        .and(header("cookie", "_csrf=csrf-123; auth0=session-1"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{REDIRECT}?code=code-xyz&state=s")),
        )
        .expect(1)
        .mount(&server)
        .await;
    mount_token_exchange(&server).await;

    let tokens = authenticator(&server)
        .login_with_password(USERNAME, &password())
        .await
        .unwrap();

    assert_fresh_tokens(&tokens);
    let requests = server.received_requests().await.unwrap();
    let authorize = requests
        .iter()
        .find(|r| r.url.path() == "/authorize")
        .unwrap();
    assert_pkce_matches(&query(&authorize.url, "code_challenge"), &requests);
}

#[tokio::test]
async fn password_login_via_the_hidden_form() {
    let server = MockServer::start().await;
    mount_authorize(&server).await;
    credentials_matcher()
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<form method="post" name="hiddenform" action="/login/callback">
                 <input type="hidden" name="wa" value="wsignin1.0">
                 <input type="hidden" name="wresult" value="synthetic.result">
                 <input type="hidden" name="wctx" value="{&quot;strategy&quot;:&quot;auth0&quot;}">
               </form>"#,
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/login/callback"))
        .and(header("cookie", "_csrf=csrf-123"))
        .and(body_string_contains("wa=wsignin1.0"))
        .and(body_string_contains("wresult=synthetic.result"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{REDIRECT}?code=code-xyz&state=s")),
        )
        .expect(1)
        .mount(&server)
        .await;
    mount_token_exchange(&server).await;

    let tokens = authenticator(&server)
        .login_with_password(USERNAME, &password())
        .await
        .unwrap();
    assert_fresh_tokens(&tokens);
}

#[tokio::test]
async fn a_rejected_password_is_reported_and_not_retried() {
    let server = MockServer::start().await;
    mount_authorize(&server).await;
    credentials_matcher()
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "name": "ValidationError", "description": "Wrong email or password."
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err = authenticator(&server)
        .login_with_password(USERNAME, &password())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::LoginRejected), "{err:?}");
    // The response body never reaches the error.
    assert!(!format!("{err:?}").contains("Wrong email"));
}

#[tokio::test]
async fn a_missing_csrf_cookie_names_the_step() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/authorize"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/login?state=s"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let err = authenticator(&server)
        .login_with_password(USERNAME, &password())
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::LoginFlowChanged { step } if step.contains("_csrf")),
        "{err:?}"
    );
}

#[tokio::test]
async fn neither_redirect_nor_form_names_the_step() {
    let server = MockServer::start().await;
    mount_authorize(&server).await;
    credentials_matcher()
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<p>Please solve this captcha</p>"),
        )
        .mount(&server)
        .await;

    let err = authenticator(&server)
        .login_with_password(USERNAME, &password())
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::LoginFlowChanged { step } if step.starts_with("credentials")),
        "{err:?}"
    );
}

#[tokio::test]
async fn browser_login_round_trip() {
    let server = MockServer::start().await;
    mount_token_exchange(&server).await;
    let auth = authenticator(&server);

    let login = auth.start_browser_login().unwrap();
    let url = login.url().clone();
    assert_eq!(url.path(), "/authorize");
    assert_eq!(query(&url, "client_id"), CLIENT_ID);

    // The user logs in in a browser and pastes back where it landed.
    let callback = format!("{REDIRECT}?code=code-xyz&state={}", query(&url, "state"));
    let tokens = auth.finish_browser_login(login, &callback).await.unwrap();
    assert_fresh_tokens(&tokens);
    assert_pkce_matches(
        &query(&url, "code_challenge"),
        &server.received_requests().await.unwrap(),
    );
}

#[tokio::test]
async fn browser_login_rejects_bad_callbacks_before_any_request() {
    let server = MockServer::start().await;
    let auth = authenticator(&server);

    for (callback, expected) in [
        ("not a url", "not a URL"),
        (
            "https://elsewhere.test/callback?code=c&state=s",
            "not the configured redirect URI",
        ),
        (
            &format!("{REDIRECT}?code=c&state=wrong"),
            "state does not match this login",
        ),
    ] {
        let login = auth.start_browser_login().unwrap();
        let err = auth
            .finish_browser_login(login, callback)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::InvalidCallback { reason } if reason == expected),
            "{callback}: {err:?}"
        );
    }

    let login = auth.start_browser_login().unwrap();
    let err = auth
        .finish_browser_login(login, &format!("{REDIRECT}?error=access_denied&state=x"))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::LoginRejected), "{err:?}");

    assert!(server.received_requests().await.unwrap().is_empty());
}

fn expiring_tokens(refresh: Option<&str>) -> TokenSet {
    TokenSet {
        access_token: SecretString::from("old-access"),
        refresh_token: refresh.map(SecretString::from),
        expires_at: Timestamp::now(),
    }
}

#[tokio::test]
async fn refresh_rotates_the_refresh_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=old-refresh"))
        .and(body_string_contains(format!("client_id={CLIENT_ID}")))
        .respond_with(token_response(Some("synthetic-refresh")))
        .expect(1)
        .mount(&server)
        .await;

    let tokens = authenticator(&server)
        .refresh(&expiring_tokens(Some("old-refresh")))
        .await
        .unwrap();
    assert_fresh_tokens(&tokens);
}

#[tokio::test]
async fn refresh_keeps_the_old_refresh_token_when_none_is_sent() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(token_response(None))
        .mount(&server)
        .await;

    let tokens = authenticator(&server)
        .refresh(&expiring_tokens(Some("old-refresh")))
        .await
        .unwrap();
    assert_eq!(
        tokens
            .refresh_token
            .as_ref()
            .map(secrecy::ExposeSecret::expose_secret),
        Some("old-refresh")
    );
}

#[tokio::test]
async fn a_refused_or_missing_refresh_token_means_log_in_again() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"error": "invalid_grant"})))
        .expect(1)
        .mount(&server)
        .await;
    let auth = authenticator(&server);

    let err = auth
        .refresh(&expiring_tokens(Some("revoked")))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::LoginRequired), "{err:?}");

    // No refresh token at all: refused without a request (the mock above
    // expects exactly one).
    let err = auth.refresh(&expiring_tokens(None)).await.unwrap_err();
    assert!(matches!(err, Error::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn rate_limiting_carries_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
        .mount(&server)
        .await;

    let err = authenticator(&server)
        .refresh(&expiring_tokens(Some("r")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::RateLimited { retry_after: Some(d) } if d.as_secs() == 30),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_malformed_token_response_names_the_field() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "synthetic-access", "expires_in": "soon"
        })))
        .mount(&server)
        .await;

    let err = authenticator(&server)
        .refresh(&expiring_tokens(Some("r")))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Decode { path } if path == "expires_in"),
        "{err:?}"
    );
}
