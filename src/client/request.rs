//! Sending API requests: pacing, the bearer token, one retry after a 401
//! and one after a 429 (ADR-0001 §4, §6).

use reqwest::{RequestBuilder, StatusCode};
use secrecy::ExposeSecret as _;
use url::Url;

use super::Client;
use crate::Error;
use crate::http::retry_after;

impl Client {
    /// GETs a path on the API host and returns the JSON as it came.
    ///
    /// For data spinstack has no type for yet (ADR-0001 §8). `path` starts
    /// with `/`, e.g. `/api/me`; it cannot leave the API host.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidRequest`]: `path` is not a path on the API host.
    /// - [`Error::LoginRequired`]: no usable token, even after a refresh.
    /// - [`Error::NotFound`], [`Error::RateLimited`], [`Error::Upstream`],
    ///   [`Error::Http`]: the request failed.
    /// - [`Error::Decode`]: the response is not JSON.
    /// - [`Error::Store`]: the token store failed.
    pub async fn get_json(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<serde_json::Value, Error> {
        let url = self.api_url(path)?;
        crate::decode::json(&self.get(&url, query).await?)
    }

    /// `path` on the API host. Refuses anything that would leave it.
    pub(crate) fn api_url(&self, path: &str) -> Result<Url, Error> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err(Error::InvalidRequest {
                reason: "path must start with a single `/`",
            });
        }
        let base = &self.inner.api_base;
        let url = base.join(path).map_err(|_| Error::InvalidRequest {
            reason: "path is not a valid URL path",
        })?;
        if url.origin() != base.origin() {
            return Err(Error::InvalidRequest {
                reason: "path leaves the API host",
            });
        }
        Ok(url)
    }

    /// GETs `url` and returns the body of a successful response.
    pub(crate) async fn get(&self, url: &Url, query: &[(&str, &str)]) -> Result<Vec<u8>, Error> {
        let mut url = url.clone();
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        self.send(|http| http.get(url.clone()), false).await
    }

    /// POSTs `body` as JSON to `url` and returns the body of a successful
    /// response.
    pub(crate) async fn post_json(
        &self,
        url: &Url,
        body: &serde_json::Value,
    ) -> Result<Vec<u8>, Error> {
        self.send(|http| http.post(url.clone()).json(body), false)
            .await
    }

    /// POSTs a GraphQL request to the gateway. A 400 is an answer too: the
    /// gateway rejects a document that fails validation with 400 and the
    /// errors in the body (as the GraphQL-over-HTTP spec allows), and those
    /// errors are what the caller needs.
    pub(crate) async fn post_gateway(&self, body: &serde_json::Value) -> Result<Vec<u8>, Error> {
        let url = &self.inner.gateway;
        self.send(|http| http.post(url.clone()).json(body), true)
            .await
    }

    /// Sends the request `build` makes, with the token, pacing and retries.
    /// `build` runs again for each attempt. With `bad_request_has_body`, a
    /// 400's body is returned like a success's.
    async fn send(
        &self,
        build: impl Fn(&reqwest::Client) -> RequestBuilder,
        bad_request_has_body: bool,
    ) -> Result<Vec<u8>, Error> {
        let mut renewed = false;
        let mut retried_rate_limit = false;
        loop {
            let token = self.access_token().await?;
            self.pace().await;
            self.inner
                .requests
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // `bearer_auth` marks the header sensitive, so it is never
            // logged by reqwest or hyper.
            let response = build(&self.inner.http)
                .bearer_auth(token.expose_secret())
                .send()
                .await?;
            let status = response.status();
            if status.is_success() || (bad_request_has_body && status == StatusCode::BAD_REQUEST) {
                return Ok(response.bytes().await?.to_vec());
            }
            match status {
                StatusCode::UNAUTHORIZED if !renewed => {
                    renewed = true;
                    tracing::debug!("401 from the API; renewing the tokens and retrying once");
                    self.renew_after_rejection(&token).await?;
                }
                StatusCode::UNAUTHORIZED => return Err(Error::LoginRequired),
                StatusCode::NOT_FOUND => return Err(Error::NotFound),
                StatusCode::TOO_MANY_REQUESTS => {
                    let retry_after = retry_after(response.headers());
                    let wait = retry_after.unwrap_or(self.inner.retry_wait);
                    if retried_rate_limit || wait > self.inner.max_retry_wait {
                        return Err(Error::RateLimited { retry_after });
                    }
                    retried_rate_limit = true;
                    tracing::debug!(
                        wait_ms = wait.as_millis(),
                        "429 from the API; retrying once"
                    );
                    tokio::time::sleep(wait).await;
                }
                _ => {
                    return Err(Error::Upstream {
                        status: status.as_u16(),
                    });
                }
            }
        }
    }

    /// Waits until at least the configured pace has passed since the last
    /// request. The lock is held while waiting, so requests go out one at a
    /// time, in order.
    async fn pace(&self) {
        let mut last = self.inner.last_request.lock().await;
        if let Some(at) = *last {
            tokio::time::sleep_until(at + self.inner.pace).await;
        }
        *last = Some(tokio::time::Instant::now());
    }
}
