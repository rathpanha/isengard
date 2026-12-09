//! Tray menu picks → app behaviour.

use super::*;
use crate::tray::Command;

impl IsengardApp {
    /// Shows the tray icon and acts on its menu. Quietly does nothing when the
    /// platform has no tray.
    pub(super) fn start_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let Some((tray, commands)) = crate::tray::start() else {
            return;
        };
        self.tray = Some(tray);
        cx.spawn_in(window, async move |this, window| {
            while let Ok(command) = commands.recv_async().await {
                let alive = this
                    .update_in(window, |this, window, cx| {
                        this.run_tray_command(command, window, cx)
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn run_tray_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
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
