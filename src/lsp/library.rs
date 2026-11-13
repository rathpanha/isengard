//! Sources of library classes (JDK, Spring, Lombok …) that jdtls hands out
//! as `jdt://` documents: kept as read-only files so the editor can open them.

/// Where decompiled / attached library sources are kept (never inside a project).
pub(super) fn library_sources_dir() -> std::path::PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("isengard")
        .join("jdt-sources")
}

/// Is `path` a library source fetched from jdtls (read-only, not sent back to it)?
pub fn is_library_source(path: &std::path::Path) -> bool {
    path.starts_with(library_sources_dir())
}

/// `jdt://contents/java.base/java.util/List.java?=…` →
/// `<cache>/isengard/jdt-sources/java.base/java.util/List.java`.
pub(super) fn library_source_path(uri: &str) -> std::path::PathBuf {
    let rest = uri.strip_prefix("jdt://contents/").unwrap_or(uri);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut path = library_sources_dir();
    for part in rest
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
    {
        path.push(part.replace(['\\', ':'], "_"));
    }
    if path.extension().is_none_or(|e| e != "java") {
        path.set_extension("java");
    }
    path
}

pub(super) fn write_library_source(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|current| current == text) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A previous copy is read-only; replace it.
    let _ = std::fs::remove_file(path);
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jdt_uris_map_to_stable_cache_files() {
        let p = library_source_path(
            "jdt://contents/java.base/java.util/List.java?=proj/%5C/lib/jrt-fs.jar%60java.base",
        );
        assert!(
            p.ends_with("jdt-sources/java.base/java.util/List.java"),
            "{p:?}"
        );
        let p = library_source_path("jdt://contents/lombok-1.18.46.jar/lombok/Data.class?=x");
        assert!(p.ends_with("lombok-1.18.46.jar/lombok/Data.java"), "{p:?}");
        let p = library_source_path("jdt://contents/../../etc/passwd?=x");
        assert!(p.starts_with(library_sources_dir()), "no escaping: {p:?}");
        assert!(is_library_source(&p));
        assert!(!is_library_source(std::path::Path::new(
            "/home/u/project/A.java"
        )));
    }
}
