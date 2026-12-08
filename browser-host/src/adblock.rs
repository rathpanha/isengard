//! Network-level ad / tracker blocking with Brave's `adblock` engine
//! (EasyList + EasyPrivacy). Lists are downloaded into the host's data dir,
//! never bundled; the engine loads from the cached copy at start and a
//! background thread refreshes lists older than a week.
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const LISTS: &[(&str, &str)] = &[
    ("easylist.txt", "https://easylist.to/easylist/easylist.txt"),
    (
        "easyprivacy.txt",
        "https://easylist.to/easylist/easyprivacy.txt",
    ),
];
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

fn dir() -> PathBuf {
    browser_proto::data_dir().join("filters")
}

fn build(dir: &Path) -> Option<Engine> {
    let mut set = FilterSet::new(false);
    let mut any = false;
    for (name, _) in LISTS {
        if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
            set.add_filter_list(text, ParseOptions::default());
            any = true;
        }
    }
    any.then(|| Engine::new_with_filter_set(set))
}

fn stale(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_none_or(|age| age > MAX_AGE)
}

/// Loads cached lists now and refreshes stale / missing ones in a thread.
/// Until a list exists nothing is blocked (pages are never held up for it).
pub fn start() {
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    *ENGINE.lock().unwrap() = build(&dir);
    std::thread::spawn(move || {
        let mut changed = false;
        for (name, url) in LISTS {
            let path = dir.join(name);
            if !stale(&path) {
                continue;
            }
            match ureq::get(*url).call().and_then(|mut r| r.body_mut().read_to_string()) {
                Ok(text) if text.len() > 10_000 => {
                    let tmp = path.with_extension("tmp");
                    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
                        changed = true;
                    }
                }
                Ok(_) => eprintln!("adblock: {name} came back too short, keeping the old copy"),
                Err(e) => eprintln!("adblock: could not fetch {name}: {e}"),
            }
        }
        if changed {
            *ENGINE.lock().unwrap() = build(&dir);
            eprintln!("adblock: filter lists refreshed");
        }
    });
}

/// Whether a subresource request should be cancelled. `kind` is an adblock
/// request type (`script`, `image`, `xhr`, …).
pub fn should_block(url: &str, source_url: &str, kind: &str) -> bool {
    let guard = ENGINE.lock().unwrap();
    let Some(engine) = guard.as_ref() else {
        return false;
    };
    let Ok(request) = Request::new(url, source_url, kind, "GET") else {
        return false;
    };
    let result = engine.check_network_request(&request);
    result.should_block()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_blocks_third_party_and_spares_first_party() {
        let mut set = FilterSet::new(false);
        set.add_filter_list("||doubleclick.net^$third-party\n".into(), ParseOptions::default());
        *ENGINE.lock().unwrap() = Some(Engine::new_with_filter_set(set));
        assert!(should_block(
            "https://ad.doubleclick.net/x.js",
            "https://news.example/",
            "script"
        ));
        assert!(!should_block(
            "https://news.example/app.js",
            "https://news.example/",
            "script"
        ));
    }
}
