//! Language Server Protocol client (IntelliSense).
//!
//! Kit owns completion / hover / definition UI; this module speaks JSON-RPC to
//! servers. Binaries resolve **app-local first** (`…/isengard/lsp/bin`), then
//! system `PATH`. Install downloads into the app data dir (no global `-g` /
//! brew / pip into the user toolchain).

#[cfg(test)]
mod baseline;
mod bridge;
mod client;
#[cfg(test)]
mod crash_tests;
mod edits;
#[cfg(test)]
mod features;
mod host;
mod install;
mod java;
mod library;
mod progress;
mod protocol;
mod registry;
mod uri;
mod watched;

pub use bridge::install_tab_accepts_completion;
pub use client::LspClient;
pub use edits::{apply_text_edits, replace_edit, workspace_edit_file_edits};
pub use host::{
    AttachOutcome, CatalogServer, LspEvent, LspHost, MissingServerOffer, ServerDisplayStatus,
    apply_diagnostics, path_for_diagnostics,
};
pub use install::{
    InstallRecipe, bun_install, install_lombok, is_app_local, lsp_root, recipe_for_command,
    resolve_command, run_install, run_uninstall,
};
pub use java::{JDTLS_MIN_JAVA, JavaLaunch, data_dir as java_data_dir, find_lombok};
pub use library::is_library_source;
pub use progress::{OUTCOME_SHOWN, PROGRESS_STALE, ProgressPhase, server_label};
pub use registry::ResolvedServerSpec;
pub use watched::{FILE_CHANGED, FILE_CREATED, FILE_DELETED};
