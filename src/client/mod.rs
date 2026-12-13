//! The API client: Peloton's API with the token lifecycle, pacing and
//! retries handled for the caller (ADR-0001 §4, §6).
//!
//! ```no_run
//! use spinstack::auth::AuthConfig;
//! use spinstack::store::FileStore;
//! use spinstack::{Client, PasswordSource, SecretString};
//!
//! # async fn example() -> Result<(), spinstack::Error> {
//! let config = AuthConfig::new("<client id>", "my-app/1.0 (+https://example.com/my-app)");
//! let client = Client::builder(config)
//!     .token_store(FileStore::new("tokens.json"))
//!     // Optional: lets the client log in again by itself when the refresh
//!     // token dies. Without it, that is `Error::LoginRequired`.
//!     .password(PasswordSource::new("rider@example.com", || {
//!         Ok(SecretString::from(std::env::var("PELOTON_PASSWORD")?))
//!     }))
//!     .build()?;
//!
//! let me = client.me().await?;
//! println!("logged in as {}", me.id);
//! # Ok(())
//! # }
//! ```

pub(crate) mod graphql;
mod password;
mod request;
mod tokens;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tokio::sync::{Mutex, OnceCell};
use url::Url;

pub use password::PasswordSource;

use crate::auth::{AuthConfig, Authenticator};
use crate::ids::UserId;
use crate::store::{MemoryStore, TokenStore};
use crate::{Error, TokenSet};

const DEFAULT_API_BASE: &str = "https://api.onepeloton.com/";
const DEFAULT_GATEWAY: &str = "https://gql-graphql-gateway.prod.k8s.onepeloton.com/graphql";
const DEFAULT_PLATFORM: &str = "web";
const DEFAULT_PACE: Duration = Duration::from_millis(500);
const DEFAULT_RETRY_WAIT: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RETRY_WAIT: Duration = Duration::from_secs(120);
const DEFAULT_REFRESH_MARGIN: Duration = Duration::from_secs(300);
const DEFAULT_LOGIN_COOLDOWN: Duration = Duration::from_secs(3600);

/// A logged-in client for Peloton's API.
///
/// Cloning is cheap and clones share everything: tokens, pacing, the cached
/// user id. Share one client across tasks rather than building several,
/// so pacing and refreshes stay coordinated.
///
/// The client loads tokens from its store on first use, refreshes them
/// shortly before they expire (one refresh at a time, and under the store's
/// lock), and saves the rotated tokens before using them. A 401 leads to
/// one refresh and one retry; a 429 to one retry after the wait Peloton
/// asks for.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    auth: Authenticator,
    http: reqwest::Client,
    api_base: Url,
    gateway: Url,
    store: Box<dyn TokenStore>,
    password: Option<PasswordSource>,
    /// The tokens in use. Held across a refresh, so concurrent requests
    /// wait for it and share the result.
    tokens: Mutex<Option<TokenSet>>,
    /// When the last request was sent, for pacing.
    last_request: Mutex<Option<tokio::time::Instant>>,
    /// API and gateway requests sent, retries included.
    requests: std::sync::atomic::AtomicU64,
    pace: Duration,
    retry_wait: Duration,
    max_retry_wait: Duration,
    refresh_margin: Duration,
    login_cooldown: Duration,
    /// When an unattended login last failed, as this process saw it.
    failed_login: std::sync::Mutex<Option<jiff::Timestamp>>,
    pub(crate) user_id: OnceCell<UserId>,
}

impl Client {
    /// Starts building a client. `config` carries the client id and
    /// User-Agent, which the caller must supply (ADR-0001 §9).
    #[must_use]
    pub fn builder(config: AuthConfig) -> ClientBuilder {
        ClientBuilder {
            config,
            store: None,
            password: None,
            api_base: crate::auth::constant_url(DEFAULT_API_BASE),
            gateway: crate::auth::constant_url(DEFAULT_GATEWAY),
            platform: Some(DEFAULT_PLATFORM.to_owned()),
            pace: DEFAULT_PACE,
            retry_wait: DEFAULT_RETRY_WAIT,
            max_retry_wait: DEFAULT_MAX_RETRY_WAIT,
            refresh_margin: DEFAULT_REFRESH_MARGIN,
            login_cooldown: DEFAULT_LOGIN_COOLDOWN,
        }
    }

    pub(crate) fn inner(&self) -> &Inner {
        &self.inner
    }

    /// How many API and gateway requests this client (and its clones) has
    /// sent, retries included. Logins and token refreshes are not counted.
    #[must_use]
    pub fn requests_made(&self) -> u64 {
        self.inner
            .requests
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The authenticator the client logs in and refreshes with, for a
    /// first login before the store holds any tokens.
    #[must_use]
    pub fn authenticator(&self) -> &Authenticator {
        &self.inner.auth
    }
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("api_base", &self.inner.api_base.as_str())
            .field("password", &self.inner.password)
            .finish_non_exhaustive()
    }
}

/// Configures a [`Client`]. Made by [`Client::builder`].
pub struct ClientBuilder {
    config: AuthConfig,
    store: Option<Box<dyn TokenStore>>,
    password: Option<PasswordSource>,
    api_base: Url,
    gateway: Url,
    platform: Option<String>,
    pace: Duration,
    retry_wait: Duration,
    max_retry_wait: Duration,
    refresh_margin: Duration,
    login_cooldown: Duration,
}

impl ClientBuilder {
    /// Where tokens are kept between runs. Default: a [`MemoryStore`],
    /// which forgets them at exit; most programs want a
    /// [`FileStore`](crate::store::FileStore) or their own store.
    #[must_use]
    pub fn token_store(mut self, store: impl TokenStore + 'static) -> Self {
        self.store = Some(Box::new(store));
        self
    }

    /// Lets the client log in again by itself when the refresh token is
    /// refused. Without one, that is [`Error::LoginRequired`].
    #[must_use]
    pub fn password(mut self, source: PasswordSource) -> Self {
        self.password = Some(source);
        self
    }

    /// The API's base URL; only its scheme, host and port are used.
    /// Default `https://api.onepeloton.com/`. For tests against a mock
    /// server.
    #[must_use]
    pub fn api_base(mut self, url: Url) -> Self {
        self.api_base = url;
        self
    }

    /// The GraphQL gateway's URL, used for the Stack and the schedule.
    /// Default Peloton's production gateway. For tests against a mock
    /// server.
    #[must_use]
    pub fn gateway(mut self, url: Url) -> Self {
        self.gateway = url;
        self
    }

    /// The `Peloton-Platform` header sent with every API request, or `None`
    /// to send none. Default `web`, the platform the login belongs to.
    #[must_use]
    pub fn platform(mut self, platform: Option<String>) -> Self {
        self.platform = platform;
        self
    }

    /// The least time between two API requests. Default 500 ms.
    #[must_use]
    pub fn pace(mut self, pace: Duration) -> Self {
        self.pace = pace;
        self
    }

    /// How long to wait before retrying a 429 that has no `Retry-After`.
    /// Default 60 s.
    #[must_use]
    pub fn retry_wait(mut self, wait: Duration) -> Self {
        self.retry_wait = wait;
        self
    }

    /// The longest wait the client accepts before retrying a 429; a longer
    /// `Retry-After` is returned at once as [`Error::RateLimited`]. Default
    /// 120 s.
    #[must_use]
    pub fn max_retry_wait(mut self, wait: Duration) -> Self {
        self.max_retry_wait = wait;
        self
    }

    /// How long before expiry the access token is refreshed. Default
    /// 5 minutes.
    #[must_use]
    pub fn refresh_margin(mut self, margin: Duration) -> Self {
        self.refresh_margin = margin;
        self
    }

    /// After an unattended login fails, how long the client waits before
    /// trying another (ADR-0002 §5). Default one hour; zero turns the
    /// cooldown off.
    #[must_use]
    pub fn login_cooldown(mut self, cooldown: Duration) -> Self {
        self.login_cooldown = cooldown;
        self
    }

    /// Builds the client. Nothing is requested yet: tokens are loaded on
    /// the first API call.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidRequest`]: the platform is not a valid header
    ///   value.
    /// - [`Error::Http`]: the HTTP client cannot be built (no usable TLS
    ///   configuration on this system).
    pub fn build(self) -> Result<Client, Error> {
        let mut headers = HeaderMap::new();
        if let Some(platform) = &self.platform {
            let value = HeaderValue::from_str(platform).map_err(|_| Error::InvalidRequest {
                reason: "platform is not a valid header value",
            })?;
            headers.insert(HeaderName::from_static("peloton-platform"), value);
        }
        let http = crate::auth::client_builder(&self.config)
            .default_headers(headers)
            .build()?;
        let auth = Authenticator::new(self.config)?;
        Ok(Client {
            inner: Arc::new(Inner {
                auth,
                http,
                api_base: self.api_base,
                gateway: self.gateway,
                store: self
                    .store
                    .unwrap_or_else(|| Box::new(MemoryStore::default())),
                password: self.password,
                tokens: Mutex::new(None),
                last_request: Mutex::new(None),
                requests: std::sync::atomic::AtomicU64::new(0),
                pace: self.pace,
                retry_wait: self.retry_wait,
                max_retry_wait: self.max_retry_wait,
                refresh_margin: self.refresh_margin,
                login_cooldown: self.login_cooldown,
                failed_login: std::sync::Mutex::new(None),
                user_id: OnceCell::new(),
            }),
        })
    }
}

impl fmt::Debug for ClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientBuilder")
            .field("api_base", &self.api_base.as_str())
            .field("platform", &self.platform)
            .field("pace", &self.pace)
            .finish_non_exhaustive()
    }
}
