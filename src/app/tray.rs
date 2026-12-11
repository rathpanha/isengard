//! Tray menu picks → app behaviour.

use super::*;
use crate::tray::Command;

/// Runs a tray pick on the newest open Isengard window. `false` when there is
/// none (every window was closed), so the caller can open one first.
pub fn run_tray_command_on_active(command: Command, cx: &mut App) -> bool {
    let Some(entity) = cx
        .try_global::<super::actions::ActiveIsengard>()
        .and_then(|g| g.0.upgrade())
    else {
        return false;
    };
    // Windows hold a `Root`, not the app itself, so go by the app's own handle.
    let handle = entity.read(cx).window_handle;
    handle
        .update(cx, |_, window, cx| {
            entity.update(cx, |app, cx| app.run_tray_command(command, window, cx))
        })
        .is_ok()
}

/// Raises the newest window and opens the screenshot editor on `img` (a capture
/// taken before any window existed).
pub fn open_screenshot_on_active(img: image::RgbaImage, cx: &mut App) {
    let Some(entity) = cx
        .try_global::<super::actions::ActiveIsengard>()
        .and_then(|g| g.0.upgrade())
    else {
        return;
    };
    let handle = entity.read(cx).window_handle;
    _ = handle.update(cx, |_, window, cx| {
        window.activate_window();
        entity.update(cx, |app, cx| app.open_screenshot_editor(img, window, cx))
    });
}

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
            Command::NewWindow => window.dispatch_action(Box::new(NewWindow), cx),
            Command::OpenFolder => {
                window.activate_window();
                window.dispatch_action(Box::new(OpenFolder), cx);
            }
            Command::CheckForUpdates => {
                window.activate_window();
                window.dispatch_action(Box::new(CheckForUpdates), cx);
            }
            Command::Quit => {
                self.close_only = false;
                self.quit(cx)
            }
        }
    }
}
