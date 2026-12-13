//! The API client against a mock server: token lifecycle, pacing, retries.
//!
//! Every value here is synthetic: no real client id, account or token.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::json;
use spinstack::auth::AuthConfig;
use spinstack::store::{BoxFuture, StoreGuard, TokenStore};
use spinstack::{Client, ClientBuilder, Error, PasswordSource, StoreError, TokenSet};
use url::Url;
use wiremock::matchers::{
    body_partial_json, body_string_contains, header, method, path, query_param,
};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const USER_AGENT: &str = "spinstack-tests/1.0";
const REDIRECT: &str = "https://app.example.test/callback";
const USER_ID: &str = "0123456789abcdef0123456789abcdef";

/// A store the test can inspect and change while the client runs.
#[derive(Default)]
struct TestStore {
    tokens: Mutex<Option<TokenSet>>,
    fail_saves: AtomicBool,
    saves: AtomicUsize,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl TestStore {
    fn holding(tokens: TokenSet) -> Arc<Self> {
        let store = Self::default();
        *store.tokens.lock().unwrap() = Some(tokens);
        Arc::new(store)
    }

    fn put(&self, tokens: TokenSet) {
        *self.tokens.lock().unwrap() = Some(tokens);
    }

    fn access(&self) -> Option<String> {
        self.tokens
            .lock()
            .unwrap()
            .as_ref()
            .map(|t| t.access_token.expose_secret().to_owned())
    }

    fn refresh(&self) -> Option<String> {
        self.tokens.lock().unwrap().as_ref().and_then(|t| {
            t.refresh_token
                .as_ref()
                .map(|r| r.expose_secret().to_owned())
        })
    }
}

struct Shared(Arc<TestStore>);

impl TokenStore for Shared {
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>> {
        Box::pin(async move { Ok(self.0.tokens.lock().unwrap().clone()) })
    }

    fn save<'a>(&'a self, tokens: &'a TokenSet) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            if self.0.fail_saves.load(Ordering::SeqCst) {
                return Err(StoreError::Io(std::io::Error::other("disk full")));
            }
            self.0.saves.fetch_add(1, Ordering::SeqCst);
            self.0.put(tokens.clone());
            Ok(())
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        Box::pin(async move {
            let guard = Arc::clone(&self.0.lock).lock_owned().await;
            Ok(StoreGuard::new(guard))
        })
    }
}

fn tokens(access: &str, refresh: &str, expires_in_secs: i64) -> TokenSet {
    TokenSet {
        access_token: SecretString::from(access),
        refresh_token: Some(SecretString::from(refresh)),
        expires_at: Timestamp::now()
            .checked_add(SignedDuration::from_secs(expires_in_secs))
            .unwrap(),
    }
}

/// Valid for two days.
fn valid(access: &str, refresh: &str) -> TokenSet {
    tokens(access, refresh, 172_800)
}

/// Inside the default five-minute refresh margin.
fn expiring(access: &str, refresh: &str) -> TokenSet {
    tokens(access, refresh, 60)
}

fn builder(server: &MockServer, store: &Arc<TestStore>) -> ClientBuilder {
    let base = Url::parse(&server.uri()).unwrap();
    let config = AuthConfig::new("test-client-id", USER_AGENT)
        .with_auth_base(base.clone())
        .with_redirect_uri(Url::parse(REDIRECT).unwrap());
    Client::builder(config)
        .api_base(base)
        .token_store(Shared(Arc::clone(store)))
        .pace(Duration::ZERO)
        .retry_wait(Duration::from_millis(10))
}

fn client(server: &MockServer, store: &Arc<TestStore>) -> Client {
    builder(server, store).build().unwrap()
}

fn me_body() -> serde_json::Value {
    json!({ "id": USER_ID, "username": "synthetic_rider", "total_workouts": 3 })
}

fn token_body(access: &str, refresh: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "access_token": access, "refresh_token": refresh, "expires_in": 172_800,
    }))
}

/// `POST /oauth/token` refreshing with `refresh`.
fn refresh_with(refresh: &str) -> wiremock::MockBuilder {
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains(format!("refresh_token={refresh}")))
}

fn me_with(access: &str) -> wiremock::MockBuilder {
    Mock::given(method("GET"))
        .and(path("/api/me"))
        .and(header("authorization", format!("Bearer {access}")))
}

#[tokio::test]
async fn requests_carry_the_token_and_headers() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    me_with("access-1")
        .and(header("user-agent", USER_AGENT))
        .and(header("peloton-platform", "web"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let me = client(&server, &store).me().await.unwrap();
    assert_eq!(me.id.to_string(), USER_ID);
    assert_eq!(me.username.as_deref(), Some("synthetic_rider"));
    // Not modelled, but kept.
    assert_eq!(me.extra["total_workouts"], 3);
}

#[tokio::test]
async fn expiring_tokens_are_refreshed_and_saved_before_use() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2"))
        .expect(1)
        .mount(&server)
        .await;
    me_with("access-2")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;

    client(&server, &store).me().await.unwrap();

    assert_eq!(store.access().as_deref(), Some("access-2"));
    assert_eq!(store.refresh().as_deref(), Some("refresh-2"));
    let paths: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.path().to_owned())
        .collect();
    assert_eq!(paths, ["/oauth/token", "/api/me"]);
}

#[tokio::test]
async fn a_401_renews_once_and_retries() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    me_with("access-1")
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2"))
        .expect(1)
        .mount(&server)
        .await;
    me_with("access-2")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;

    client(&server, &store).me().await.unwrap();
    assert_eq!(store.access().as_deref(), Some("access-2"));
}

#[tokio::test]
async fn a_second_401_is_login_required() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(401))
        .expect(2)
        .mount(&server)
        .await;
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2"))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server, &store).me().await.unwrap_err();
    assert!(matches!(err, Error::LoginRequired), "{err:?}");
}

/// Answers 401, but first lets "another process" renew the stored tokens,
/// as if it had refreshed while this request was in flight.
struct RenewElsewhereThen401(Arc<TestStore>);

impl Respond for RenewElsewhereThen401 {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.put(valid("access-other", "refresh-other"));
        ResponseTemplate::new(401)
    }
}

#[tokio::test]
async fn tokens_another_process_renewed_are_used_without_refreshing() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    me_with("access-1")
        .respond_with(RenewElsewhereThen401(Arc::clone(&store)))
        .expect(1)
        .mount(&server)
        .await;
    me_with("access-other")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;
    // Spending refresh-1 now would be wrong: the other process already did.
    Mock::given(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(400))
        .expect(0)
        .mount(&server)
        .await;

    client(&server, &store).me().await.unwrap();
    assert_eq!(store.saves.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn concurrent_requests_share_one_refresh() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2").set_delay(Duration::from_millis(50)))
        .expect(1)
        .mount(&server)
        .await;
    me_with("access-2")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(3)
        .mount(&server)
        .await;

    let client = client(&server, &store);
    let (a, b, c) = tokio::join!(client.me(), client.me(), client.me());
    a.unwrap();
    b.unwrap();
    c.unwrap();
    assert_eq!(store.saves.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_failed_save_fails_the_call_before_the_token_is_used() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    store.fail_saves.store(true, Ordering::SeqCst);
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(0)
        .mount(&server)
        .await;

    let err = client(&server, &store).me().await.unwrap_err();
    assert!(matches!(err, Error::Store(StoreError::Io(_))), "{err:?}");
}

#[tokio::test]
async fn a_refused_refresh_without_a_password_is_login_required() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    refresh_with("refresh-1")
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let err = client(&server, &store).me().await.unwrap_err();
    assert!(matches!(err, Error::LoginRequired), "{err:?}");
}

#[tokio::test]
async fn an_empty_store_without_a_password_is_login_required() {
    let server = MockServer::start().await;
    let store = Arc::new(TestStore::default());

    let err = client(&server, &store).me().await.unwrap_err();
    assert!(matches!(err, Error::LoginRequired), "{err:?}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Mounts a short, working password login that ends in `access-login`.
async fn mount_login(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/authorize"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/login?state=auth0-state")
                .insert_header("set-cookie", "_csrf=csrf-1; Path=/"),
        )
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .and(body_partial_json(json!({
            "username": "rider@example.test", "password": "synthetic-password",
        })))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", format!("{REDIRECT}?code=c1")),
        )
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_partial_json(
            json!({ "grant_type": "authorization_code" }),
        ))
        .respond_with(token_body("access-login", "refresh-login"))
        .expect(1)
        .mount(server)
        .await;
}

fn password_source(calls: &Arc<AtomicUsize>) -> PasswordSource {
    let calls = Arc::clone(calls);
    PasswordSource::new("rider@example.test", move || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(SecretString::from("synthetic-password"))
    })
}

#[tokio::test]
async fn a_refused_refresh_logs_in_again_with_the_password_source() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    refresh_with("refresh-1")
        .respond_with(ResponseTemplate::new(400))
        .expect(1)
        .mount(&server)
        .await;
    mount_login(&server).await;
    me_with("access-login")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;

    let calls = Arc::new(AtomicUsize::new(0));
    let client = builder(&server, &store)
        .password(password_source(&calls))
        .build()
        .unwrap();
    client.me().await.unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.access().as_deref(), Some("access-login"));
}

#[tokio::test]
async fn a_failing_password_source_is_reported() {
    let server = MockServer::start().await;
    let store = Arc::new(TestStore::default());
    let client = builder(&server, &store)
        .password(PasswordSource::new("rider@example.test", || {
            Err("keychain locked".into())
        }))
        .build()
        .unwrap();

    let err = client.me().await.unwrap_err();
    assert!(matches!(err, Error::PasswordUnavailable(_)), "{err:?}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_429_is_retried_once_after_retry_after() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server, &store);
    client.me().await.unwrap();
    // The retry counts as a request.
    assert_eq!(client.requests_made(), 2);
}

#[tokio::test]
async fn a_second_429_is_rate_limited() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/me"))
        // No Retry-After: the configured 10 ms wait applies.
        .respond_with(ResponseTemplate::new(429))
        .expect(2)
        .mount(&server)
        .await;

    let err = client(&server, &store).me().await.unwrap_err();
    assert!(
        matches!(err, Error::RateLimited { retry_after: None }),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_retry_after_beyond_the_limit_is_returned_at_once() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "3600"))
        .expect(1)
        .mount(&server)
        .await;

    let started = Instant::now();
    let err = client(&server, &store).me().await.unwrap_err();
    assert!(
        matches!(err, Error::RateLimited { retry_after: Some(d) } if d == Duration::from_secs(3600)),
        "{err:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn statuses_map_to_errors() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/missing"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(path("/api/broken"))
        .respond_with(ResponseTemplate::new(503).set_body_string("upstream detail"))
        .mount(&server)
        .await;
    let client = client(&server, &store);

    let err = client.get_json("/api/missing", &[]).await.unwrap_err();
    assert!(matches!(err, Error::NotFound), "{err:?}");
    let err = client.get_json("/api/broken", &[]).await.unwrap_err();
    assert!(matches!(err, Error::Upstream { status: 503 }), "{err:?}");
    assert!(!format!("{err:?}").contains("upstream detail"));
}

#[tokio::test]
async fn requests_are_paced() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/x"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(3)
        .mount(&server)
        .await;
    let client = builder(&server, &store)
        .pace(Duration::from_millis(100))
        .build()
        .unwrap();

    let started = Instant::now();
    for _ in 0..3 {
        client.get_json("/api/x", &[]).await.unwrap();
    }
    // Three requests, two gaps.
    assert!(started.elapsed() >= Duration::from_millis(200));
}

#[tokio::test]
async fn get_json_sends_the_query_and_returns_the_json() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/thing"))
        .and(query_param("joins", "ride,ride.instructor"))
        .and(query_param("limit", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [1, 2] })))
        .expect(1)
        .mount(&server)
        .await;

    let value = client(&server, &store)
        .get_json(
            "/api/thing",
            &[("joins", "ride,ride.instructor"), ("limit", "2")],
        )
        .await
        .unwrap();
    assert_eq!(value, json!({ "data": [1, 2] }));
}

#[tokio::test]
async fn get_json_never_leaves_the_api_host() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    let client = client(&server, &store);

    for path in [
        "https://elsewhere.example.test/api/me",
        "//elsewhere.example.test/api/me",
        "api/me",
        "",
    ] {
        let err = client.get_json(path, &[]).await.unwrap_err();
        assert!(
            matches!(err, Error::InvalidRequest { .. }),
            "{path}: {err:?}"
        );
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_user_id_is_fetched_once() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server, &store);
    assert_eq!(client.user_id().await.unwrap().to_string(), USER_ID);
    assert_eq!(client.clone().user_id().await.unwrap().to_string(), USER_ID);
}

#[tokio::test]
async fn a_response_without_an_id_is_a_decode_error() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    Mock::given(path("/api/me"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "username": "synthetic_rider" })),
        )
        .mount(&server)
        .await;

    let err = client(&server, &store).me().await.unwrap_err();
    assert!(matches!(err, Error::Decode { .. }), "{err:?}");
    assert!(!err.to_string().contains("synthetic_rider"));
}

#[tokio::test]
async fn requests_rejected_together_share_one_refresh() {
    let server = MockServer::start().await;
    let store = TestStore::holding(valid("access-1", "refresh-1"));
    // Both requests are in flight with access-1 when it is rejected.
    me_with("access-1")
        .respond_with(ResponseTemplate::new(401).set_delay(Duration::from_millis(50)))
        .expect(2)
        .mount(&server)
        .await;
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2"))
        .expect(1)
        .mount(&server)
        .await;
    me_with("access-2")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .expect(2)
        .mount(&server)
        .await;

    let client = client(&server, &store);
    let (a, b) = tokio::join!(client.me(), client.me());
    a.unwrap();
    b.unwrap();
    assert_eq!(store.saves.load(Ordering::SeqCst), 1);
}

/// A login whose password Auth0 rejects; `/authorize` must be reached
/// exactly `attempts` times.
async fn mount_rejected_login(server: &MockServer, attempts: u64) {
    Mock::given(method("GET"))
        .and(path("/authorize"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/login?state=auth0-state")
                .insert_header("set-cookie", "_csrf=csrf-1; Path=/"),
        )
        .expect(attempts)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .respond_with(ResponseTemplate::new(401))
        .mount(server)
        .await;
}

async fn mount_dead_refresh(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .respond_with(ResponseTemplate::new(403))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_rejected_unattended_login_pauses_further_attempts() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    mount_dead_refresh(&server).await;
    // One attempt only: the second call must not reach Auth0.
    mount_rejected_login(&server, 1).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let client = builder(&server, &store)
        .password(password_source(&calls))
        .build()
        .unwrap();

    let err = client.me().await.unwrap_err();
    assert!(matches!(err, Error::LoginRejected), "{err:?}");

    let err = client.me().await.unwrap_err();
    let Error::LoginCoolingDown { until } = err else {
        panic!("expected LoginCoolingDown, got {err:?}");
    };
    let wait = until.duration_since(Timestamp::now());
    assert!(wait.as_mins() > 55 && wait.as_mins() <= 60, "{wait:?}");
    // The password was not even fetched the second time.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_cooldown_survives_a_new_process_through_the_file_store() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokens.json");
    let file = spinstack::store::FileStore::new(&path);
    file.save(&expiring("access-1", "refresh-1")).await.unwrap();
    mount_dead_refresh(&server).await;
    mount_rejected_login(&server, 1).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let unused = Arc::new(TestStore::default());
    let client = |store| {
        builder(&server, &unused)
            .token_store(store)
            .password(password_source(&calls))
            .build()
            .unwrap()
    };

    let err = client(spinstack::store::FileStore::new(&path))
        .me()
        .await
        .unwrap_err();
    assert!(matches!(err, Error::LoginRejected), "{err:?}");

    // A fresh client, as a cron job's next run would be.
    let err = client(spinstack::store::FileStore::new(&path))
        .me()
        .await
        .unwrap_err();
    assert!(matches!(err, Error::LoginCoolingDown { .. }), "{err:?}");
    // No secret in the cooldown file.
    let saved = std::fs::read_to_string(dir.path().join("tokens.json.login")).unwrap();
    assert!(saved.contains("failed_login_at"), "{saved}");
    assert!(!saved.contains("synthetic-password"));
}

#[tokio::test]
async fn an_expired_cooldown_allows_a_login_and_success_clears_it() {
    let server = MockServer::start().await;
    let store = spinstack::store::MemoryStore::with_tokens(expiring("access-1", "refresh-1"));
    let two_hours_ago = Timestamp::now()
        .checked_sub(SignedDuration::from_hours(2))
        .unwrap();
    store.set_failed_login(Some(two_hours_ago)).await.unwrap();
    mount_dead_refresh(&server).await;
    mount_login(&server).await;
    me_with("access-login")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .mount(&server)
        .await;
    let calls = Arc::new(AtomicUsize::new(0));
    let unused = Arc::new(TestStore::default());
    let client = builder(&server, &unused)
        .token_store(store.clone())
        .password(password_source(&calls))
        .build()
        .unwrap();

    client.me().await.unwrap();
    assert_eq!(store.failed_login().await.unwrap(), None);
}

#[tokio::test]
async fn a_zero_cooldown_turns_it_off() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    mount_dead_refresh(&server).await;
    mount_rejected_login(&server, 2).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let client = builder(&server, &store)
        .password(password_source(&calls))
        .login_cooldown(Duration::ZERO)
        .build()
        .unwrap();

    for _ in 0..2 {
        let err = client.me().await.unwrap_err();
        assert!(matches!(err, Error::LoginRejected), "{err:?}");
    }
}

#[tokio::test]
async fn a_rate_limited_unattended_login_pauses_further_attempts_too() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    mount_dead_refresh(&server).await;
    Mock::given(method("GET"))
        .and(path("/authorize"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/login?state=auth0-state")
                .insert_header("set-cookie", "_csrf=csrf-1; Path=/"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    // Auth0's answer when it is close to locking the account.
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .respond_with(ResponseTemplate::new(429))
        .expect(1)
        .mount(&server)
        .await;
    let calls = Arc::new(AtomicUsize::new(0));
    let client = builder(&server, &store)
        .password(password_source(&calls))
        .build()
        .unwrap();

    let err = client.me().await.unwrap_err();
    assert!(matches!(err, Error::RateLimited { .. }), "{err:?}");
    let err = client.me().await.unwrap_err();
    assert!(matches!(err, Error::LoginCoolingDown { .. }), "{err:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_call_dropped_during_a_refresh_still_saves_the_rotated_tokens() {
    let server = MockServer::start().await;
    let store = TestStore::holding(expiring("access-1", "refresh-1"));
    refresh_with("refresh-1")
        .respond_with(token_body("access-2", "refresh-2").set_delay(Duration::from_millis(300)))
        .expect(1)
        .mount(&server)
        .await;
    me_with("access-2")
        .respond_with(ResponseTemplate::new(200).set_body_json(me_body()))
        .mount(&server)
        .await;
    let client = client(&server, &store);

    // The caller gives up while Auth0 is answering the refresh.
    let gave_up = tokio::time::timeout(Duration::from_millis(50), client.me()).await;
    assert!(gave_up.is_err());

    // The refresh finishes anyway, and its tokens are saved.
    tokio::time::timeout(Duration::from_secs(5), async {
        while store.refresh().as_deref() != Some("refresh-2") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the rotated tokens were never saved");
    // The next call uses them without refreshing again.
    client.me().await.unwrap();
}
