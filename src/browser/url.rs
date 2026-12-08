//! What the address bar means: a URL, a host name, or a search.

/// A search engine the Browser can use. `%s` in `url` is the query.
pub struct Engine {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
}

/// Built-in engines, privacy-minded first. The first one is the default.
pub const ENGINES: &[Engine] = &[
    Engine {
        id: "duckduckgo",
        name: "DuckDuckGo",
        url: "https://duckduckgo.com/?q=%s",
    },
    Engine {
        id: "brave",
        name: "Brave Search",
        url: "https://search.brave.com/search?q=%s",
    },
    Engine {
        id: "startpage",
        name: "Startpage",
        url: "https://www.startpage.com/do/search?q=%s",
    },
    Engine {
        id: "ecosia",
        name: "Ecosia",
        url: "https://www.ecosia.org/search?q=%s",
    },
    Engine {
        id: "qwant",
        name: "Qwant",
        url: "https://www.qwant.com/?q=%s",
    },
    Engine {
        id: "google",
        name: "Google",
        url: "https://www.google.com/search?q=%s",
    },
    Engine {
        id: "bing",
        name: "Bing",
        url: "https://www.bing.com/search?q=%s",
    },
];

/// `custom` in `config.json`: the user's own URL template.
pub const CUSTOM: &str = "custom";

/// The URL template to search with: the chosen built-in engine, the custom
/// one (only if it has a `%s`), else DuckDuckGo.
pub fn search_template(engine: &str, custom: &str) -> String {
    if engine == CUSTOM && custom.contains("%s") {
        return custom.to_string();
    }
    ENGINES
        .iter()
        .find(|e| e.id == engine)
        .unwrap_or(&ENGINES[0])
        .url
        .to_string()
}

/// Display name for the chosen engine.
pub fn search_name(engine: &str, custom: &str) -> String {
    if engine == CUSTOM && custom.contains("%s") {
        return url::Url::parse(&custom.replace("%s", "x"))
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "Custom".into());
    }
    ENGINES
        .iter()
        .find(|e| e.id == engine)
        .unwrap_or(&ENGINES[0])
        .name
        .to_string()
}

/// Turn address-bar text into a URL to load; `None` for blank input.
/// `template` is a search URL with `%s` (see [`search_template`]).
pub fn normalize(input: &str, template: &str) -> Option<String> {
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
    Some(template.replace("%s", &query))
}

fn has_scheme(text: &str) -> bool {
    if text.starts_with("about:") || text.starts_with("data:") || text.starts_with("view-source:") {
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
    use super::*;

    fn ddg(input: &str) -> Option<String> {
        normalize(input, &search_template("", ""))
    }

    #[test]
    fn urls_hosts_and_searches() {
        assert_eq!(ddg("  "), None);
        assert_eq!(ddg("https://a.com/x").as_deref(), Some("https://a.com/x"));
        assert_eq!(ddg("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(
            ddg("example.com/a?b=1").as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            ddg("localhost:8080").as_deref(),
            Some("http://localhost:8080")
        );
        assert_eq!(
            ddg("192.168.1.2/x").as_deref(),
            Some("http://192.168.1.2/x")
        );
        assert_eq!(ddg("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(
            ddg("view-source:https://a.b").as_deref(),
            Some("view-source:https://a.b")
        );
        assert_eq!(
            ddg("rust lifetimes").as_deref(),
            Some("https://duckduckgo.com/?q=rust+lifetimes")
        );
        assert_eq!(
            ddg("hello").as_deref(),
            Some("https://duckduckgo.com/?q=hello")
        );
        assert_eq!(
            ddg("what is a.b?").as_deref(),
            Some("https://duckduckgo.com/?q=what+is+a.b%3F")
        );
    }

    #[test]
    fn the_chosen_engine_decides_where_a_search_goes() {
        let google = search_template("google", "");
        assert_eq!(
            normalize("rust lang", &google).as_deref(),
            Some("https://www.google.com/search?q=rust+lang")
        );
        // Unknown ids fall back to DuckDuckGo; a custom engine needs its `%s`.
        assert_eq!(search_template("nope", ""), ENGINES[0].url);
        assert_eq!(
            search_template(CUSTOM, "https://x.test/?q="),
            ENGINES[0].url
        );
        let custom = search_template(CUSTOM, "https://x.test/?q=%s");
        assert_eq!(
            normalize("a b", &custom).as_deref(),
            Some("https://x.test/?q=a+b")
        );
        assert_eq!(search_name(CUSTOM, "https://x.test/?q=%s"), "x.test");
        assert_eq!(search_name("brave", ""), "Brave Search");
    }
}
