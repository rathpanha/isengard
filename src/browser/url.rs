//! What the address bar means: a URL, a host name, or a search.
const SEARCH: &str = "https://duckduckgo.com/?q=";

/// Turn address-bar text into a URL to load; `None` for blank input.
pub fn normalize(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    if has_scheme(text) {
        return Some(text.to_string());
    }
    if !text.contains(char::is_whitespace) && looks_like_host(text) {
        let local = is_local(text);
        return Some(format!("{}://{text}", if local { "http" } else { "https" }));
    }
    let query: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
    Some(format!("{SEARCH}{query}"))
}

fn has_scheme(text: &str) -> bool {
    if text.starts_with("about:") || text.starts_with("data:") {
        return true;
    }
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    !rest.is_empty()
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

fn host_part(text: &str) -> &str {
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    &text[..end]
}

fn is_local(text: &str) -> bool {
    let host = host_part(text);
    let name = host.rsplit_once(':').map_or(host, |(h, _)| h);
    name == "localhost"
        || name.starts_with("127.")
        || name.starts_with("192.168.")
        || name.starts_with("10.")
}

fn looks_like_host(text: &str) -> bool {
    let host = host_part(text);
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (n, true),
        _ => (host, false),
    };
    if name == "localhost" {
        return true;
    }
    let labelled = name.contains('.')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    labelled || (port && !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn urls_hosts_and_searches() {
        assert_eq!(normalize("  "), None);
        assert_eq!(
            normalize("https://a.com/x").as_deref(),
            Some("https://a.com/x")
        );
        assert_eq!(
            normalize("example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            normalize("example.com/a?b=1").as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            normalize("localhost:8080").as_deref(),
            Some("http://localhost:8080")
        );
        assert_eq!(
            normalize("192.168.1.2/x").as_deref(),
            Some("http://192.168.1.2/x")
        );
        assert_eq!(normalize("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(
            normalize("rust lifetimes").as_deref(),
            Some("https://duckduckgo.com/?q=rust+lifetimes")
        );
        assert_eq!(
            normalize("hello").as_deref(),
            Some("https://duckduckgo.com/?q=hello")
        );
        assert_eq!(
            normalize("what is a.b?").as_deref(),
            Some("https://duckduckgo.com/?q=what+is+a.b%3F")
        );
    }
}
