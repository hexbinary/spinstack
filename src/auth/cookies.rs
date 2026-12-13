//! The few cookies a password login needs, kept for Auth0's own origin.
//!
//! Auth0 sets a `_csrf` cookie and its session cookies on the login page
//! and expects them back until it issues the code. That is all the cookie
//! handling the login needs, so this replaces a general-purpose jar (and
//! the dozen crates behind one). Cookies are only ever sent back to the
//! origin that set them; `Domain` and `Path` are ignored, which is safe
//! because nothing leaves that origin.

use reqwest::Response;
use reqwest::header::{HeaderValue, SET_COOKIE};
use url::{Origin, Url};
use zeroize::Zeroizing;

/// Cookies for one origin, by name.
pub(super) struct CookieJar {
    origin: Origin,
    cookies: Vec<(String, Zeroizing<String>)>,
}

impl CookieJar {
    /// An empty jar that accepts and sends cookies for `base`'s origin only.
    pub(super) fn for_origin(base: &Url) -> Self {
        Self {
            origin: base.origin(),
            cookies: Vec::new(),
        }
    }

    /// Takes the `Set-Cookie` headers of a response from the jar's origin.
    pub(super) fn absorb(&mut self, response: &Response) {
        if response.url().origin() != self.origin {
            return;
        }
        for header in response.headers().get_all(SET_COOKIE) {
            if let Ok(header) = header.to_str() {
                self.set(header);
            }
        }
    }

    /// Applies one `Set-Cookie` value. A cookie set empty or expired with
    /// `Max-Age=0` or less is removed.
    fn set(&mut self, header: &str) {
        let mut parts = header.split(';');
        let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else {
            return;
        };
        let (name, value) = (name.trim(), value.trim().trim_matches('"'));
        if name.is_empty() {
            return;
        }
        let expired = parts.any(|attribute| {
            attribute.split_once('=').is_some_and(|(key, age)| {
                key.trim().eq_ignore_ascii_case("max-age")
                    && age.trim().parse::<i64>().is_ok_and(|age| age <= 0)
            })
        });
        self.cookies.retain(|(existing, _)| existing != name);
        if !expired && !value.is_empty() {
            self.cookies
                .push((name.to_owned(), Zeroizing::new(value.to_owned())));
        }
    }

    /// A cookie's value, if the jar holds it.
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.cookies
            .iter()
            .find(|(existing, _)| existing == name)
            .map(|(_, value)| value.as_str())
    }

    /// The `Cookie` header to send with a request to `url`, if any.
    pub(super) fn header_for(&self, url: &Url) -> Option<HeaderValue> {
        if url.origin() != self.origin || self.cookies.is_empty() {
            return None;
        }
        let joined = Zeroizing::new(
            self.cookies
                .iter()
                .map(|(name, value)| format!("{name}={}", value.as_str()))
                .collect::<Vec<_>>()
                .join("; "),
        );
        let mut header = HeaderValue::from_str(&joined).ok()?;
        header.set_sensitive(true);
        Some(header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar() -> CookieJar {
        CookieJar::for_origin(&Url::parse("https://auth.example.test/authorize").unwrap())
    }

    fn header(jar: &CookieJar, url: &str) -> Option<String> {
        jar.header_for(&Url::parse(url).unwrap())
            .map(|value| value.to_str().unwrap().to_owned())
    }

    #[test]
    fn keeps_name_and_value_and_ignores_attributes() {
        let mut jar = jar();
        jar.set("_csrf=abc; Path=/; HttpOnly; Secure; SameSite=None");
        jar.set("auth0=\"s%3Axyz\"; Path=/; Max-Age=3600");
        assert_eq!(jar.get("_csrf"), Some("abc"));
        assert_eq!(
            header(&jar, "https://auth.example.test/usernamepassword/login").as_deref(),
            Some("_csrf=abc; auth0=s%3Axyz")
        );
    }

    #[test]
    fn a_later_cookie_replaces_and_an_expired_one_removes() {
        let mut jar = jar();
        jar.set("a=1");
        jar.set("b=2");
        jar.set("a=3");
        jar.set("b=gone; Max-Age=0");
        assert_eq!(jar.get("a"), Some("3"));
        assert_eq!(jar.get("b"), None);
        jar.set("a=; Path=/");
        assert_eq!(header(&jar, "https://auth.example.test/"), None);
    }

    #[test]
    fn cookies_never_go_to_another_origin() {
        let mut jar = jar();
        jar.set("_csrf=abc");
        assert!(header(&jar, "https://auth.example.test/x").is_some());
        assert_eq!(header(&jar, "https://members.example.test/callback"), None);
        assert_eq!(header(&jar, "http://auth.example.test/x"), None);
        assert_eq!(header(&jar, "https://auth.example.test:8443/x"), None);
    }

    #[test]
    fn malformed_values_are_ignored() {
        let mut jar = jar();
        jar.set("no-equals-sign");
        jar.set("=nameless");
        assert_eq!(header(&jar, "https://auth.example.test/"), None);
    }

    #[test]
    fn the_header_is_marked_sensitive() {
        let mut jar = jar();
        jar.set("_csrf=abc");
        let value = jar
            .header_for(&Url::parse("https://auth.example.test/").unwrap())
            .unwrap();
        assert!(value.is_sensitive());
    }
}
