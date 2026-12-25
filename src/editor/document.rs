use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// Image extensions GPUI can load via `img(path)` (see `ImageFormat`).
/// SVG is UTF-8 text with Edit/Preview (not a pure image tab).
const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff",
];

/// In-memory buffer id prefix (`untitled:1`, `untitled:2`, …). Not a real path.
const UNTITLED_PREFIX: &str = "untitled:";
/// Read-only git diff preview tab (`isengard-diff:</abs/path>`).
const DIFF_PREFIX: &str = "isengard-diff:";
/// Read-only conflict compare tab (`isengard-conflict:</abs/path>`).
const CONFLICT_PREFIX: &str = "isengard-conflict:";

/// True when `path` should open as an image preview instead of a text editor.
pub fn is_image(path: &Path) -> bool {
    image_mime(path).is_some()
}

/// MIME type for a raster image path GPUI can preview, if the extension matches.
pub fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    IMAGE_EXTENSIONS
        .iter()
        .find(|known| ext.eq_ignore_ascii_case(known))
        .map(|ext| match *ext {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            "ico" => "image/ico",
            "tif" | "tiff" => "image/tiff",
            _ => "application/octet-stream",
        })
}

/// Buffers above this size open in large-file mode: no language server, no
/// indent guides (matches Kit's synchronous-parse cutoff). A 20k-line lock file
/// is ~500 KB. Highlighting has its own, higher cutoff in Kit
/// (`MAX_HIGHLIGHT_BYTES`).
pub const LARGE_FILE_BYTES: usize = 256 * 1024;

/// True when a buffer of `len` bytes should skip the heavy per-edit features.
pub fn is_large(len: usize) -> bool {
    len > LARGE_FILE_BYTES
}

/// Reads a file for editing. Fails for files that are not valid UTF-8 text.
pub fn read_text(path: &Path) -> anyhow::Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("{} is not a UTF-8 text file", path.display()))
}

pub fn write_text(path: &Path, text: &str) -> anyhow::Result<()> {
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// True for welcome-screen buffers that have no path on disk yet.
pub fn is_untitled(path: &Path) -> bool {
    path.to_string_lossy().starts_with(UNTITLED_PREFIX)
}

/// True for Source Control diff preview tabs (not a real file).
pub fn is_diff_preview(path: &Path) -> bool {
    path.to_string_lossy().starts_with(DIFF_PREFIX)
}

/// True for conflict Current|Incoming preview tabs (not a real file).
pub fn is_conflict_preview(path: &Path) -> bool {
    path.to_string_lossy().starts_with(CONFLICT_PREFIX)
}

/// Diff or conflict virtual tabs (skip session restore / dirty save paths).
pub fn is_git_preview(path: &Path) -> bool {
    is_diff_preview(path) || is_conflict_preview(path)
}

/// Worktree file behind a diff/conflict virtual tab, if any.
pub fn git_preview_worktree_path(path: &Path) -> Option<PathBuf> {
    let s = path.to_string_lossy();
    s.strip_prefix(DIFF_PREFIX)
        .or_else(|| s.strip_prefix(CONFLICT_PREFIX))
        .map(PathBuf::from)
}

/// Virtual path for a read-only git diff of `file` (absolute working-tree path).
pub fn diff_preview_path(file: &Path) -> PathBuf {
    PathBuf::from(format!("{DIFF_PREFIX}{}", file.display()))
}

/// Virtual path for a read-only conflict compare of `file`.
pub fn conflict_preview_path(file: &Path) -> PathBuf {
    PathBuf::from(format!("{CONFLICT_PREFIX}{}", file.display()))
}

/// Virtual path for an unsaved buffer (`untitled:1`).
pub fn untitled_path(id: u64) -> PathBuf {
    PathBuf::from(format!("{UNTITLED_PREFIX}{id}"))
}

/// Tab / status label: `Untitled-1` for virtual buffers, else the file name.
pub fn tab_label(path: &Path) -> String {
    if let Some(id) = untitled_id(path) {
        return format!("Untitled-{id}");
    }
    let s = path.to_string_lossy();
    if let Some(file) = s.strip_prefix(DIFF_PREFIX) {
        return format!("{} (Diff)", file_name(Path::new(file)));
    }
    if let Some(file) = s.strip_prefix(CONFLICT_PREFIX) {
        return format!("{} (Conflict)", file_name(Path::new(file)));
    }
    file_name(path)
}

fn untitled_id(path: &Path) -> Option<u64> {
    path.to_string_lossy()
        .strip_prefix(UNTITLED_PREFIX)?
        .parse()
        .ok()
}

/// Next free `untitled.txt` / `untitled1.txt` / … under `dir`.
pub fn unique_new_file_path(dir: &Path) -> PathBuf {
    let first = dir.join("untitled.txt");
    if !first.exists() {
        return first;
    }
    let mut n = 1u32;
    loop {
        let path = dir.join(format!("untitled{n}.txt"));
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}

/// Next free `New Folder` / `New Folder 1` / … under `dir`.
pub fn unique_new_folder_path(dir: &Path) -> PathBuf {
    let first = dir.join("New Folder");
    if !first.exists() {
        return first;
    }
    let mut n = 1u32;
    loop {
        let path = dir.join(format!("New Folder {n}"));
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}

/// Validates a single path segment for New File / New Folder / Rename.
pub fn validate_entry_name(name: &str) -> Result<&str, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Name is required.");
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err("Name cannot contain path separators.");
    }
    if name == "." || name == ".." {
        return Err("Invalid name.");
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn read_write_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("app.js");
        write_text(&path, "const x = 1;\n").unwrap();
        assert_eq!(read_text(&path).unwrap(), "const x = 1;\n");
    }

    #[test]
    fn large_file_threshold() {
        assert!(!is_large(LARGE_FILE_BYTES));
        assert!(is_large(LARGE_FILE_BYTES + 1));
    }

    #[test]
    fn rejects_binary_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("blob.bin");
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_text(&path).is_err());
    }

    #[test]
    fn detects_image_extensions() {
        assert!(is_image(Path::new("shot.PNG")));
        assert!(is_image(Path::new("a/b/photo.jpeg")));
        // SVG is text + preview (Language::Svg), not a raster image tab.
        assert!(!is_image(Path::new("icon.svg")));
        assert!(!is_image(Path::new("readme.md")));
        assert!(!is_image(Path::new("blob.bin")));
    }

    #[test]
    fn untitled_helpers() {
        let p = untitled_path(3);
        assert!(is_untitled(&p));
        assert!(!is_untitled(Path::new("/tmp/x.txt")));
        assert_eq!(tab_label(&p), "Untitled-3");
        assert_eq!(tab_label(Path::new("/tmp/x.txt")), "x.txt");
    }

    #[test]
    fn unique_new_file_skips_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(unique_new_file_path(dir), dir.join("untitled.txt"));
        std::fs::write(dir.join("untitled.txt"), "").unwrap();
        assert_eq!(unique_new_file_path(dir), dir.join("untitled1.txt"));
        std::fs::write(dir.join("untitled1.txt"), "").unwrap();
        assert_eq!(unique_new_file_path(dir), dir.join("untitled2.txt"));
    }

    #[test]
    fn unique_new_folder_skips_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(unique_new_folder_path(dir), dir.join("New Folder"));
        std::fs::create_dir(dir.join("New Folder")).unwrap();
        assert_eq!(unique_new_folder_path(dir), dir.join("New Folder 1"));
    }

    #[test]
    fn validates_entry_names() {
        assert_eq!(validate_entry_name("  app.rs  ").unwrap(), "app.rs");
        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("..").is_err());
    }
}
