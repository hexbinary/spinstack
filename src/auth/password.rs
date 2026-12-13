//! Unattended login with a username and password: the steps Peloton's web
//! login page performs, driven without a browser.
//!
//! 1. **Authorize.** `GET /authorize` with the PKCE challenge, following
//!    redirects to the login page. Auth0 sets a `_csrf` cookie and may issue
//!    its own `state`.
//! 2. **Credentials.** `POST /usernamepassword/login` with the username,
//!    password, `_csrf` and `state`.
//! 3. **To the callback.** Auth0 answers with a redirect, or with a hidden
//!    form to submit first; either way, follow until a `Location` carries
//!    `?code=`. The callback itself is never requested.
//! 4. **Exchange** the code for tokens.
//!
//! Each failure names its step in [`Error::LoginFlowChanged`], so when
//! Peloton changes the flow the error says where.

use reqwest::header::{ACCEPT, COOKIE, LOCATION, ORIGIN, REFERER};
use reqwest::{RequestBuilder, Response, StatusCode};
use secrecy::{ExposeSecret as _, SecretString};
use url::Url;

use super::cookies::CookieJar;
use super::html::parse_hidden_form;
use super::pkce::{Pkce, random_token};
use super::{Authenticator, client_builder, unexpected_status};
use crate::{Error, TokenSet};

/// More redirects than any real login takes; past this the flow is broken.
const MAX_REDIRECTS: usize = 12;

impl Authenticator {
    /// Logs in with a username and password, with no person involved.
    ///
    /// Each call keeps its own cookies, so nothing from one login leaks
    /// into another. A rejected password is reported, never retried.
    ///
    /// # Errors
    ///
    /// - [`Error::LoginRejected`]: Peloton refused the credentials.
    /// - [`Error::LoginFlowChanged`]: a step did not look as expected
    ///   (Peloton changed its login, or asked for 2FA or a captcha).
    /// - [`Error::RateLimited`], [`Error::Upstream`], [`Error::Http`],
    ///   [`Error::Decode`], [`Error::Random`]: the login did not complete.
    pub async fn login_with_password(
        &self,
        username: &str,
        password: &SecretString,
    ) -> Result<TokenSet, Error> {
        let mut session = Session {
            http: client_builder(&self.config).build()?,
            jar: CookieJar::for_origin(&self.config.auth_base),
        };
        let pkce = Pkce::generate()?;
        let nonce = random_token()?;

        // 1. Authorize, through to the login page.
        let authorize = self
            .config
            .authorize_url(&random_token()?, &nonce, &pkce.challenge);
        let login_page = session.follow_redirects(authorize).await?;
        if !login_page.status().is_success() {
            return Err(unexpected_status(&login_page));
        }
        let login_url = login_page.url().clone();
        let state = query_param(&login_url, "state").ok_or(Error::LoginFlowChanged {
            step: "authorize: no state on the login page",
        })?;
        let csrf = session
            .jar
            .get("_csrf")
            .ok_or(Error::LoginFlowChanged {
                step: "authorize: no _csrf cookie",
            })?
            .to_owned();

        // 2. Credentials.
        let body = serde_json::json!({
            "client_id": self.config.client_id,
            "redirect_uri": self.config.redirect_uri.as_str(),
            "tenant": self.config.tenant,
            "response_type": "code",
            "scope": self.config.scope,
            "audience": self.config.audience,
            "_csrf": csrf,
            "state": state,
            "_intstate": "deprecated",
            "nonce": nonce,
            "username": username,
            "password": password.expose_secret(),
            "connection": self.config.connection,
            "code_challenge": pkce.challenge,
            "code_challenge_method": "S256",
        });
        let mut request = session
            .http
            .post(self.config.endpoint("/usernamepassword/login"))
            .header(ORIGIN, origin(&self.config.auth_base))
            .header(REFERER, login_url.as_str())
            .header(ACCEPT, "*/*")
            .json(&body);
        if let Some(auth0_client) = &self.config.auth0_client {
            request = request.header("Auth0-Client", auth0_client);
        }
        let credentials = session.send(request).await?;
        match credentials.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(Error::LoginRejected),
            StatusCode::TOO_MANY_REQUESTS => return Err(unexpected_status(&credentials)),
            _ => {}
        }

        // 3. To the callback: a redirect, or a hidden form to submit first.
        let next = if let Some(location) = location(&credentials) {
            location
        } else {
            let base = credentials.url().clone();
            let page = credentials.text().await?;
            let form = parse_hidden_form(&page).ok_or(Error::LoginFlowChanged {
                step: "credentials: neither a redirect nor a form",
            })?;
            let action = base
                .join(&form.action)
                .map_err(|_| Error::LoginFlowChanged {
                    step: "credentials: form action is not a URL",
                })?;
            let submit = session.http.post(action).form(&form.fields);
            let submitted = session.send(submit).await?;
            location(&submitted).ok_or(Error::LoginFlowChanged {
                step: "form submission: no redirect",
            })?
        };
        let code = self.follow_to_code(&mut session, next).await?;

        // 4. Exchange. A refused code here means the flow went wrong, not
        // that the caller passed a bad callback.
        self.exchange_code(&code, &pkce.verifier)
            .await
            .map_err(|err| match err {
                Error::InvalidCallback { .. } => Error::LoginFlowChanged {
                    step: "token exchange: code refused",
                },
                other => other,
            })
    }

    /// Follows redirects from `url` until one points at the redirect URI,
    /// and returns the code it carries. The redirect URI itself is never
    /// requested: it is Peloton's web app, and the code is all we need.
    async fn follow_to_code(&self, session: &mut Session, mut url: Url) -> Result<String, Error> {
        for _ in 0..MAX_REDIRECTS {
            if self.config.is_redirect(&url) {
                return query_param(&url, "code").ok_or(Error::LoginFlowChanged {
                    step: "callback: no code",
                });
            }
            let get = session.http.get(url);
            let response = session.send(get).await?;
            url = location(&response).ok_or(Error::LoginFlowChanged {
                step: "to the callback: redirects stopped early",
            })?;
        }
        Err(Error::LoginFlowChanged {
            step: "to the callback: too many redirects",
        })
    }
}

/// One login's HTTP client and cookies. Dropped when the login ends, so
/// nothing carries over to the next.
struct Session {
    http: reqwest::Client,
    jar: CookieJar,
}

impl Session {
    /// Sends a request with the jar's cookies and keeps the ones it sets.
    async fn send(&mut self, request: RequestBuilder) -> Result<Response, Error> {
        let mut request = request.build()?;
        if let Some(cookies) = self.jar.header_for(request.url()) {
            request.headers_mut().insert(COOKIE, cookies);
        }
        let response = self.http.execute(request).await?;
        self.jar.absorb(&response);
        Ok(response)
    }

    /// Requests `url` and follows redirects until a response is not one.
    async fn follow_redirects(&mut self, mut url: Url) -> Result<Response, Error> {
        for _ in 0..MAX_REDIRECTS {
            let get = self.http.get(url);
            let response = self.send(get).await?;
            match location(&response) {
                Some(next) => url = next,
                None => return Ok(response),
            }
        }
        Err(Error::LoginFlowChanged {
            step: "authorize: too many redirects",
        })
    }
}

/// The response's `Location`, resolved against the URL it came from.
fn location(response: &Response) -> Option<Url> {
    if !response.status().is_redirection() {
        return None;
    }
    let value = response.headers().get(LOCATION)?.to_str().ok()?;
    response.url().join(value).ok()
}

fn query_param(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// `scheme://host[:port]`, as browsers send in `Origin`.
fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}
