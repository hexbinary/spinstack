//! Reading the one HTML page the login meets: Auth0 sometimes answers the
//! credentials with a self-submitting form of hidden fields instead of a
//! redirect. Only that shape is understood; this is not an HTML parser.

/// A form's `action` and its hidden fields, in document order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HiddenForm {
    pub(crate) action: String,
    pub(crate) fields: Vec<(String, String)>,
}

/// The first `<form>` with an `action`, with every
/// `<input type="hidden">` that has a `name`. `None` without such a form.
pub(crate) fn parse_hidden_form(html: &str) -> Option<HiddenForm> {
    let mut action = None;
    let mut fields = Vec::new();
    for (name, attrs) in tags(html) {
        if name.eq_ignore_ascii_case("form") && action.is_none() {
            action = attr(&attrs, "action")
                .filter(|a| !a.is_empty())
                .map(unescape);
        } else if name.eq_ignore_ascii_case("input")
            && attr(&attrs, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"))
            && let Some(field) = attr(&attrs, "name")
        {
            let value = attr(&attrs, "value").unwrap_or_default();
            fields.push((unescape(field), unescape(value)));
        }
    }
    action.map(|action| HiddenForm { action, fields })
}

/// An attribute's raw value, matching its name case-insensitively.
fn attr<'a>(attrs: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| *v)
}

/// Every start tag in `html`: its name and its attributes.
///
/// Works on bytes: every delimiter it looks for is ASCII, and slicing a
/// UTF-8 string at an ASCII byte is always a valid character boundary.
fn tags(html: &str) -> Vec<(&str, Vec<(&str, &str)>)> {
    let bytes = html.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(offset) = html[i..].find('<') {
        i += offset + 1;
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        if i == start {
            continue; // `</x>`, `<!-- -->`, `<!doctype>`: not a start tag
        }
        let name = &html[start..i];
        let mut attrs = Vec::new();
        loop {
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
                i += 1;
            }
            if i >= bytes.len() || bytes[i] == b'>' {
                break;
            }
            let name_start = i;
            while i < bytes.len()
                && !matches!(bytes[i], b'=' | b'>' | b'/')
                && !bytes[i].is_ascii_whitespace()
            {
                i += 1;
            }
            let attr_name = &html[name_start..i];
            let mut value = "";
            if i < bytes.len() && bytes[i] == b'=' {
                i += 1;
                if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                    let quote = bytes[i];
                    i += 1;
                    let value_start = i;
                    while i < bytes.len() && bytes[i] != quote {
                        i += 1;
                    }
                    value = &html[value_start..i];
                    i = (i + 1).min(bytes.len());
                } else {
                    let value_start = i;
                    while i < bytes.len() && bytes[i] != b'>' && !bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    value = &html[value_start..i];
                }
            }
            if !attr_name.is_empty() {
                attrs.push((attr_name, value));
            }
        }
        out.push((name, attrs));
    }
    out
}

/// Decodes the HTML character references Auth0 uses in attribute values:
/// the named basics and numeric (`&#39;`, `&#x2F;`). Anything else is kept
/// as written.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest.find(';').and_then(|semi| {
            let entity = &rest[1..semi];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .map(|hex| u32::from_str_radix(hex, 16))
                    .or_else(|| entity.strip_prefix('#').map(str::parse::<u32>))
                    .and_then(Result::ok)
                    .and_then(char::from_u32),
            };
            ch.map(|c| (c, semi))
        });
        if let Some((c, semi)) = decoded {
            out.push(c);
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_auth0_hidden_form() {
        let html = r#"<!DOCTYPE html><html><body>
            <form method="post" name="hiddenform" action="https://auth.example/login/callback?a=1&amp;b=2">
              <input type="hidden" name="wa" value="wsignin1.0">
              <input type="hidden" name="wresult" value="eyJhbGciOi&#x2E;sig"/>
              <input name="wctx" type='hidden' value='{&quot;strategy&quot;:&quot;auth0&quot;}'>
              <input type="submit" name="go" value="Submit">
              <noscript><p>Script is disabled.</p></noscript>
            </form>
            <script>document.forms[0].submit()</script></body></html>"#;
        assert_eq!(
            parse_hidden_form(html),
            Some(HiddenForm {
                action: "https://auth.example/login/callback?a=1&b=2".to_owned(),
                fields: vec![
                    ("wa".to_owned(), "wsignin1.0".to_owned()),
                    ("wresult".to_owned(), "eyJhbGciOi.sig".to_owned()),
                    ("wctx".to_owned(), r#"{"strategy":"auth0"}"#.to_owned()),
                ],
            })
        );
    }

    #[test]
    fn no_form_means_none() {
        assert_eq!(
            parse_hidden_form("<html><p>Wrong email or password.</p></html>"),
            None
        );
        assert_eq!(parse_hidden_form(""), None);
        assert_eq!(parse_hidden_form("<form method=post>"), None);
    }

    #[test]
    fn unknown_or_broken_references_are_kept() {
        assert_eq!(
            unescape("a &copy; b & c &#xZZ; &#38;"),
            "a &copy; b & c &#xZZ; &"
        );
    }

    #[test]
    fn survives_truncated_markup() {
        assert_eq!(
            parse_hidden_form(
                r#"<form action="/x"><input type="hidden" name="a" value="unterminated"#
            )
            .map(|f| f.action),
            Some("/x".to_owned())
        );
        assert_eq!(parse_hidden_form("<"), None);
        assert_eq!(parse_hidden_form("<form action="), None);
    }
}
