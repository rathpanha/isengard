//! Tray menu picks → app behaviour.

use super::*;
use crate::tray::Command;

impl IsengardApp {
    /// One tray menu pick (the tray itself lives in `main.rs`).
    pub(crate) fn run_tray_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            // The OS selection UI takes over; the window is raised once the
            // capture is ready (see `start_screenshot`).
            Command::Screenshot => self.start_region_screenshot(window, cx),
            Command::Show => window.activate_window(),
            Command::OpenFolder => {
                window.activate_window();
                window.dispatch_action(Box::new(OpenFolder), cx);
            }
            Command::CheckForUpdates => {
                window.activate_window();
                window.dispatch_action(Box::new(CheckForUpdates), cx);
            }
            Command::Quit => self.quit(cx),
        }
    }
}
