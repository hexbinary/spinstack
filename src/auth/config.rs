use url::Url;

/// What a login needs to know about Peloton's identity provider.
///
/// [`AuthConfig::new`] takes the two values spinstack never ships (ADR-0001
/// §9): the OAuth client id of Peloton's web app and the User-Agent to send.
/// Everything else defaults to what Peloton's web app uses today and can be
/// overridden, which is also how tests point the login at a mock server.
#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub(crate) client_id: String,
    pub(crate) user_agent: String,
    pub(crate) auth0_client: Option<String>,
    pub(crate) auth_base: Url,
    pub(crate) redirect_uri: Url,
    pub(crate) audience: String,
    pub(crate) scope: String,
    pub(crate) tenant: String,
    pub(crate) connection: String,
}

const AUTH_BASE: &str = "https://auth.onepeloton.com";
const REDIRECT_URI: &str = "https://members.onepeloton.com/callback";
const AUDIENCE: &str = "https://api.onepeloton.com/";
const SCOPE: &str = "offline_access openid peloton-api.members:default";
const TENANT: &str = "peloton-prod";
const CONNECTION: &str = "pelo-user-password";

/// Parses one of the URL constants above. They are fixed strings, checked by
/// the `defaults_parse` test, so this cannot fail at runtime.
#[allow(clippy::expect_used)]
pub(crate) fn constant_url(s: &str) -> Url {
    Url::parse(s).expect("URL constant is valid")
}

impl AuthConfig {
    /// A configuration with Peloton's defaults.
    ///
    /// - `client_id`: the OAuth client id of Peloton's web app. It is public
    ///   (any browser loading Peloton's login page sends it), but spinstack
    ///   does not ship it: see the README.
    /// - `user_agent`: sent on every request. Identify your application.
    pub fn new(client_id: impl Into<String>, user_agent: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            user_agent: user_agent.into(),
            auth0_client: None,
            auth_base: constant_url(AUTH_BASE),
            redirect_uri: constant_url(REDIRECT_URI),
            audience: AUDIENCE.to_owned(),
            scope: SCOPE.to_owned(),
            tenant: TENANT.to_owned(),
            connection: CONNECTION.to_owned(),
        }
    }

    /// The `Auth0-Client` value to send with the login, if Peloton requires
    /// one. Not sent unless set.
    #[must_use]
    pub fn with_auth0_client(mut self, value: impl Into<String>) -> Self {
        self.auth0_client = Some(value.into());
        self
    }

    /// The identity provider's base URL (default `https://auth.onepeloton.com`).
    #[must_use]
    pub fn with_auth_base(mut self, url: Url) -> Self {
        self.auth_base = url;
        self
    }

    /// Where the identity provider sends the browser after login (default
    /// Peloton's web app callback).
    #[must_use]
    pub fn with_redirect_uri(mut self, url: Url) -> Self {
        self.redirect_uri = url;
        self
    }

    /// The API audience to request tokens for.
    #[must_use]
    pub fn with_audience(mut self, audience: impl Into<String>) -> Self {
        self.audience = audience.into();
        self
    }

    /// The OAuth scopes to request, space-separated.
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = scope.into();
        self
    }

    /// The Auth0 tenant name used by the password login.
    #[must_use]
    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = tenant.into();
        self
    }

    /// The Auth0 connection name used by the password login.
    #[must_use]
    pub fn with_connection(mut self, connection: impl Into<String>) -> Self {
        self.connection = connection.into();
        self
    }

    /// `path` on the identity provider, e.g. `/oauth/token`.
    pub(crate) fn endpoint(&self, path: &str) -> Url {
        let mut url = self.auth_base.clone();
        url.set_path(path);
        url.set_query(None);
        url
    }

    /// The `/authorize` URL that starts a login.
    pub(crate) fn authorize_url(&self, state: &str, nonce: &str, challenge: &str) -> Url {
        let mut url = self.endpoint("/authorize");
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("client_id", &self.client_id)
                .append_pair("audience", &self.audience)
                .append_pair("scope", &self.scope)
                .append_pair("response_type", "code")
                .append_pair("response_mode", "query")
                .append_pair("redirect_uri", self.redirect_uri.as_str())
                .append_pair("state", state)
                .append_pair("nonce", nonce)
                .append_pair("code_challenge", challenge)
                .append_pair("code_challenge_method", "S256");
            if let Some(auth0_client) = &self.auth0_client {
                query.append_pair("auth0Client", auth0_client);
            }
        }
        url
    }

    /// Whether `url` is the configured redirect URI (same scheme, host, port
    /// and path), whatever its query.
    pub(crate) fn is_redirect(&self, url: &Url) -> bool {
        url.scheme() == self.redirect_uri.scheme()
            && url.host_str() == self.redirect_uri.host_str()
            && url.port_or_known_default() == self.redirect_uri.port_or_known_default()
            && url.path() == self.redirect_uri.path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse() {
        let config = AuthConfig::new("client", "agent");
        assert_eq!(
            config.endpoint("/oauth/token").as_str(),
            "https://auth.onepeloton.com/oauth/token"
        );
        assert!(
            config.is_redirect(
                &Url::parse("https://members.onepeloton.com/callback?code=x").unwrap()
            )
        );
        assert!(
            !config.is_redirect(&Url::parse("https://members.onepeloton.com/elsewhere").unwrap())
        );
    }

    #[test]
    fn authorize_url_carries_the_login_parameters() {
        let url = AuthConfig::new("the-client", "agent").authorize_url("s", "n", "c");
        let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        let get = |k: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("client_id"), Some("the-client"));
        assert_eq!(get("code_challenge"), Some("c"));
        assert_eq!(get("code_challenge_method"), Some("S256"));
        assert_eq!(get("state"), Some("s"));
        assert_eq!(get("auth0Client"), None, "sent only when configured");
    }
}
