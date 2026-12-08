//! Browser tab: a view onto the one shared Chromium host process
//! (`browser-host/`, binary `isengard-browser`) that every Isengard window
//! connects to, so all windows show the same live page.
mod client;
mod url;
mod view;

pub use view::{BrowserView, SetBrowserSearchEngine};

#[cfg(test)]
pub use client::Msg;
