//! OS desktop notification plus a short sound, via the platform's own tools
//! (`notify-send` / `paplay` on Linux, `osascript` / `afplay` on macOS,
//! PowerShell toast + `SoundPlayer` on Windows).
//! Best effort: a missing tool is silently skipped.
use std::path::PathBuf;
use std::process::Stdio;

/// Mixkit "Long pop" (see docs/credits.md).
const DONE_SOUND: &[u8] = include_bytes!("../assets/sounds/agent-done.wav");

/// Played when a terminal or agent command fails (see docs/credits.md).
const FAILED_SOUND: &[u8] = include_bytes!("../assets/sounds/command-failed.wav");

/// A bundled sound written to the cache dir so a player can open it.
fn sound_file(name: &str, bytes: &[u8]) -> Option<PathBuf> {
    let path = dirs::cache_dir()?.join("isengard").join(name);
    let current = std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64);
    if !current {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, bytes).ok()?;
    }
    Some(path)
}

#[cfg(test)]
thread_local! {
    static TEST_ALERTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many notifications this test thread raised (nothing is shown in tests).
#[cfg(test)]
pub fn alerts_for_test() -> usize {
    TEST_ALERTS.with(|n| n.get())
}

#[cfg(test)]
thread_local! {
    static TEST_FAILURE_SOUNDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often this test thread asked for the failure sound (no debounce, no audio).
#[cfg(test)]
pub fn failure_sounds_for_test() -> usize {
    TEST_FAILURE_SOUNDS.with(|n| n.get())
}

/// Play the "command failed" sound. Never blocks, needs no focus, and a burst
/// of failures sounds once.
pub fn play_failure_sound() {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    #[cfg(test)]
    TEST_FAILURE_SOUNDS.with(|n| n.set(n.get() + 1));
    if cfg!(test) {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(1500)) {
            return;
        }
        *last = Some(now);
    }
    std::thread::spawn(|| {
        if let Some(file) = sound_file("command-failed.wav", FAILED_SOUND) {
            play_file(&file);
        }
    });
}

/// Show `title` / `body` and play the "complete" sound. Never blocks.
/// `on_click` runs off the UI thread when the user clicks the notification,
/// with the compositor's activation token where there is one (Linux).
pub fn alert(title: &str, body: &str, on_click: impl FnOnce(Option<String>) + Send + 'static) {
    #[cfg(test)]
    TEST_ALERTS.with(|n| n.set(n.get() + 1));
    if cfg!(test) {
        return;
    }
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || platform(&title, &body, Box::new(on_click)));
}

/// OS notification + sound, only when Isengard is not the focused app.
pub fn alert_if_in_background(title: &str, body: &str, cx: &crate::gpui::App) {
    if cx.active_window().is_some() {
        return;
    }
    alert_and_raise(title, body, cx);
}

/// OS notification + sound whose click brings the app to the front.
pub fn alert_and_raise(title: &str, body: &str, cx: &crate::gpui::App) {
    // Clicking the notification brings the app back to the front.
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    alert(title, body, move |token| {
        let _ = tx.send(token);
    });
    cx.spawn(async move |cx| {
        if let Ok(token) = rx.await {
            cx.update(|cx| {
                if let Some(window) = cx.windows().first() {
                    let _ = window.update(cx, |_, window, _| {
                        raise(window, token.as_deref());
                    });
                }
            });
        }
    })
    .detach();
}

type OnClick = Box<dyn FnOnce(Option<String>) + Send>;

/// Bring `window` to the front after a notification or tray click. `token` is
/// the compositor's activation token for that click (Wayland).
pub fn raise(window: &crate::gpui::Window, token: Option<&str>) {
    #[cfg(target_os = "linux")]
    crate::notify_linux::raise(window, token);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = token;
        window.activate_window();
        order_front(window);
    }
}

/// `activate_window` leaves a window behind others when the OS refuses focus
/// to a background app (right after the screenshot overlay, say), so also put
/// it at the top of the stack without asking for focus.
#[cfg(target_os = "macos")]
fn order_front(window: &crate::gpui::Window) {
    use objc2::rc::Retained;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI's live NSView, used on the main (UI) thread.
    let view: Option<Retained<NSView>> = unsafe { Retained::retain(h.ns_view.as_ptr().cast()) };
    if let Some(ns_window) = view.and_then(|v| v.window()) {
        if ns_window.isMiniaturized() {
            ns_window.deminiaturize(None);
        }
        ns_window.orderFrontRegardless();
    }
}

#[cfg(windows)]
fn order_front(window: &crate::gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let hwnd = h.hwnd.get() as *mut std::ffi::c_void;
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
    // SAFETY: GPUI's live window handle. Topmost-then-not puts the window above
    // the others even when Windows refuses it the foreground.
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn order_front(_: &crate::gpui::Window) {}

fn run(program: &str, args: &[&str]) -> bool {
    crate::process::command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(target_os = "linux")]
fn platform(title: &str, body: &str, on_click: OnClick) {
    // The chime must not wait for the click, so the D-Bus listener gets its own thread.
    let (t, b) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        if !crate::notify_linux::show(&t, &b, on_click) {
            // No usable notification service over D-Bus: plain notify-send.
            // Icon name of the installed app (hicolor theme); the logo, not a stock icon.
            run(
                "notify-send",
                &["-a", "Isengard", "-i", "app.isengard.edtir", &t, &b],
            );
        }
    });
    if let Some(file) = sound_file("agent-done.wav", DONE_SOUND) {
        play_file(&file);
    }
}

#[cfg(target_os = "linux")]
fn play_file(path: &std::path::Path) {
    if let Some(file) = path.to_str() {
        let _ = run("paplay", &[file]) || run("pw-play", &[file]) || run("aplay", &["-q", file]);
    }
}

#[cfg(target_os = "macos")]
fn platform(title: &str, body: &str, _on_click: OnClick) {
    // Bundled app: a system notification from Isengard itself (app icon,
    // listed under Isengard in System Settings > Notifications).
    // `cargo run` has no bundle, so it falls back to osascript.
    if !native::show(title, body) {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        run("osascript", &["-e", &script]);
    }
    if let Some(file) = sound_file("agent-done.wav", DONE_SOUND) {
        play_file(&file);
    }
}

#[cfg(target_os = "macos")]
fn play_file(path: &std::path::Path) {
    if let Some(file) = path.to_str() {
        run("afplay", &[file]);
    }
}

#[cfg(target_os = "macos")]
mod native {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
        UNUserNotificationCenter,
    };

    /// Hand the notification to the system. `false` when this process is not an
    /// app bundle (UserNotifications needs one). The first call makes macOS ask
    /// the user to allow notifications; the chime plays either way, and a denial
    /// is respected (nothing is shown).
    pub fn show(title: &str, body: &str) -> bool {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return false;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&format!("isengard-{id}")),
            &content,
            None,
        );
        let add_to = center.clone();
        let on_authorized = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            if granted.as_bool() {
                add_to.addNotificationRequest_withCompletionHandler(&request, None);
            } else if error.is_null() {
                log::info!("notifications are not allowed for Isengard");
            } else {
                // SAFETY: non-null NSError handed to the completion handler.
                log::warn!("notification authorization failed: {:?}", unsafe {
                    &*error
                });
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert,
            &on_authorized,
        );
        true
    }
}

/// Windows PowerShell's own AppUserModelID: an unpackaged exe has none, and a
/// toast needs a registered one. The toast shows under that name.
#[cfg(windows)]
const TOAST_APP_ID: &str =
    r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";

/// Text goes in through the environment so it needs no PowerShell quoting.
#[cfg(windows)]
const TOAST_SCRIPT: &str = r#"
$null = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
$null = [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual><audio silent="true"/></toast>')
$text = $xml.GetElementsByTagName('text')
$text.Item(0).InnerText = $env:ISENGARD_TOAST_TITLE
$text.Item(1).InnerText = $env:ISENGARD_TOAST_BODY
$toast = New-Object Windows.UI.Notifications.ToastNotification $xml
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($env:ISENGARD_TOAST_APP).Show($toast)
"#;

/// Toast through Windows PowerShell + the chime through `SoundPlayer` (the
/// toast itself is silent). Clicking the toast does not raise the window.
#[cfg(windows)]
fn platform(title: &str, body: &str, _on_click: OnClick) {
    let (t, b) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        powershell(
            TOAST_SCRIPT,
            &[
                ("ISENGARD_TOAST_TITLE", &t),
                ("ISENGARD_TOAST_BODY", &b),
                ("ISENGARD_TOAST_APP", TOAST_APP_ID),
            ],
        );
    });
    if let Some(file) = sound_file("agent-done.wav", DONE_SOUND) {
        play_file(&file);
    }
}

#[cfg(windows)]
fn powershell(script: &str, envs: &[(&str, &str)]) -> bool {
    let mut cmd = crate::process::command("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.status().is_ok_and(|s| s.success())
}

#[cfg(windows)]
fn play_file(path: &std::path::Path) {
    if let Some(file) = path.to_str() {
        powershell(
            "(New-Object System.Media.SoundPlayer $env:ISENGARD_SOUND).PlaySync()",
            &[("ISENGARD_SOUND", file)],
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform(_: &str, _: &str, _: OnClick) {}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn play_file(_: &std::path::Path) {}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn native_notifications_need_an_app_bundle() {
        // UserNotifications raises an exception without a bundle; the test
        // binary (like `cargo run`) has none and must take the osascript path.
        assert!(!super::native::show("title", "body"));
    }
}
