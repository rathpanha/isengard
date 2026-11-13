//! Telling a language server about files that changed on disk behind its back
//! (`workspace/didChangeWatchedFiles`): a pom edited by `git pull` or a code
//! generator reaches jdtls this way.
use std::path::PathBuf;

use serde_json::{Value, json};

use super::uri::path_to_uri;

/// jdtls `FileChangeType`.
pub const FILE_CREATED: u8 = 1;
pub const FILE_CHANGED: u8 = 2;
pub const FILE_DELETED: u8 = 3;

/// `workspace/didChangeWatchedFiles` params, in chunks (one notification per
/// chunk keeps a mass checkout from becoming one giant message).
pub fn watched_files_params(changes: &[(PathBuf, u8)]) -> Vec<Value> {
    changes
        .chunks(500)
        .map(|chunk| {
            let changes: Vec<Value> = chunk
                .iter()
                .filter_map(|(path, kind)| {
                    let uri = path_to_uri(path).ok()?;
                    Some(json!({ "uri": uri, "type": kind }))
                })
                .collect();
            json!({ "changes": changes })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::LspHost;

    #[test]
    fn changes_become_uris_in_chunks() {
        let changes: Vec<(PathBuf, u8)> = (0..1200)
            .map(|i| (PathBuf::from(format!("/p/F{i}.java")), FILE_CHANGED))
            .collect();
        let chunks = watched_files_params(&changes);
        assert_eq!(chunks.len(), 3, "500 per notification");
        let first = &chunks[0]["changes"][0];
        assert_eq!(first["uri"], "file:///p/F0.java");
        assert_eq!(first["type"], 2);
        assert_eq!(chunks[2]["changes"].as_array().unwrap().len(), 200);
        assert!(watched_files_params(&[]).is_empty());
    }

    #[test]
    fn nothing_is_sent_without_a_running_server() {
        let host = LspHost::default();
        assert!(!host.notify_watched_files("jdtls", &[("/p/pom.xml".into(), FILE_CHANGED)]));
        assert!(host.client_for_key("jdtls").is_none());
    }
}
