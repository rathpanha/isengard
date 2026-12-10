//! Screen capture and the pixel edits (pen, crop, PNG) behind the screenshot
//! tool. No GPUI in here — the UI lives in `app/screenshot.rs`.
//!
//! Capture uses `xcap` on macOS / Windows. On Linux `xcap` links pipewire
//! unconditionally (libpipewire-dev + clang at build time), and Wayland won't
//! let an app list or grab other windows anyway, so Linux only offers the
//! xdg-desktop-portal Screenshot dialog (the desktop's own screen / window /
//! region picker) via `capture_region`.
// ponytail: Linux has no display / window lists; upgrade = xcap once CI installs pipewire.

use std::io::Cursor;

use anyhow::Result;
use image::{ImageFormat, Rgba, RgbaImage, imageops};

#[derive(Clone, Debug)]
pub struct DisplayInfo {
    pub id: u32,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub id: u32,
    pub label: String,
}

/// One pen stroke in image pixel space.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub points: Vec<(f32, f32)>,
    pub color: [u8; 4],
    pub width: f32,
}

/// Pixel rectangle (top-left origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PxRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod backend {
    use super::*;
    use anyhow::anyhow;
    use xcap::{Monitor, Window};

    pub fn supported() -> bool {
        true
    }

    pub fn list_displays() -> Result<Vec<DisplayInfo>> {
        let mut out = Vec::new();
        for m in Monitor::all()? {
            let (w, h) = (m.width()?, m.height()?);
            let name = m.friendly_name().or_else(|_| m.name()).unwrap_or_default();
            out.push(DisplayInfo {
                id: m.id()?,
                label: format!("{name} · {w}×{h}"),
            });
        }
        Ok(out)
    }

    /// Pids of apps with a Dock icon. The Dock, Notification Center, Control
    /// Center and friends own on-screen windows too, but are background apps.
    #[cfg(target_os = "macos")]
    fn regular_app_pids() -> Option<std::collections::HashSet<u32>> {
        use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};
        let apps = NSWorkspace::sharedWorkspace().runningApplications();
        Some(
            apps.iter()
                .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
                .map(|a| a.processIdentifier() as u32)
                .collect(),
        )
    }

    // ponytail: Windows lists every titled top-level window; upgrade = skip
    // tool / cloaked windows.
    #[cfg(not(target_os = "macos"))]
    fn regular_app_pids() -> Option<std::collections::HashSet<u32>> {
        None
    }

    pub fn list_windows() -> Result<Vec<WindowInfo>> {
        let mut out = Vec::new();
        let regular = regular_app_pids();
        for w in Window::all()? {
            if let Some(pids) = &regular
                && !w.pid().is_ok_and(|p| pids.contains(&p))
            {
                continue;
            }
            // Skip menu-bar / helper windows: minimized, tiny or untitled.
            let (Ok(title), Ok(app)) = (w.title(), w.app_name()) else {
                continue;
            };
            if title.is_empty()
                || w.is_minimized().unwrap_or(true)
                || w.width().unwrap_or(0) < 64
                || w.height().unwrap_or(0) < 64
            {
                continue;
            }
            out.push(WindowInfo {
                id: w.id()?,
                label: if app == title {
                    app
                } else {
                    format!("{app} — {title}")
                },
            });
        }
        Ok(out)
    }

    pub fn capture_display(id: u32) -> Result<RgbaImage> {
        for m in Monitor::all()? {
            if m.id()? == id {
                return Ok(m.capture_image()?);
            }
        }
        Err(anyhow!("display {id} is gone"))
    }

    pub fn capture_window(id: u32) -> Result<RgbaImage> {
        for w in Window::all()? {
            if w.id()? == id {
                return Ok(w.capture_image()?);
            }
        }
        Err(anyhow!("window {id} is gone"))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod backend {
    use super::*;

    /// Linux: only the portal picker (`capture_region`); other Unixes: nothing.
    pub fn supported() -> bool {
        cfg!(target_os = "linux")
    }

    fn unsupported<T>() -> Result<T> {
        Err(anyhow::anyhow!(
            "this capture mode is not supported on this platform"
        ))
    }

    pub fn list_displays() -> Result<Vec<DisplayInfo>> {
        Ok(Vec::new())
    }
    pub fn list_windows() -> Result<Vec<WindowInfo>> {
        Ok(Vec::new())
    }
    pub fn capture_display(_: u32) -> Result<RgbaImage> {
        unsupported()
    }
    pub fn capture_window(_: u32) -> Result<RgbaImage> {
        unsupported()
    }
}

pub use backend::{capture_display, capture_window, list_displays, list_windows, supported};

/// Rectangle selection is the OS's own UI (macOS `screencapture`, Linux portal,
/// Windows Snipping Tool).
pub const fn region_supported() -> bool {
    cfg!(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows"
    ))
}

/// Native region capture: macOS `screencapture -i -s` draws its own dimmed
/// crosshair and captures only after the drag ends — no frozen shot to crop.
/// Blocks until the user finishes; `None` = cancelled (Esc leaves no file).
#[cfg(target_os = "macos")]
pub fn capture_region() -> Result<Option<RgbaImage>> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path = std::env::temp_dir().join(format!(
        "isengard-region-{}-{nanos}.png",
        std::process::id()
    ));
    std::process::Command::new("/usr/sbin/screencapture")
        .args(["-i", "-s", "-x"])
        .arg(&path)
        .status()?;
    if !path.exists() {
        return Ok(None);
    }
    let img = image::open(&path);
    _ = std::fs::remove_file(&path);
    Ok(Some(img?.to_rgba8()))
}

/// Linux: the xdg-desktop-portal Screenshot dialog (GNOME / KDE / ... show their
/// own picker). Blocks until the user finishes; `None` = cancelled.
#[cfg(target_os = "linux")]
pub fn capture_region() -> Result<Option<RgbaImage>> {
    use ashpd::desktop::screenshot::Screenshot;
    let uri = match futures::executor::block_on(async {
        Screenshot::request()
            .interactive(true)
            .send()
            .await?
            .response()
    }) {
        Ok(shot) => shot.uri().clone(),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let path = url::Url::parse(uri.as_str())?
        .to_file_path()
        .map_err(|()| anyhow::anyhow!("portal returned a non-file URI: {uri}"))?;
    let img = image::open(&path);
    // The portal writes into the user's Pictures folder; this one is ours to drop.
    _ = std::fs::remove_file(&path);
    Ok(Some(img?.to_rgba8()))
}

/// Windows: Snipping Tool's overlay (`ms-screenclip:`). It hands the result over
/// on the clipboard only, so wait for a *new* clipboard image; no new image
/// within the timeout (Esc, or the user gave up) = cancelled.
// ponytail: not run on a Windows machine yet; upgrade = restore the prior
// clipboard afterwards and recognise a cancel sooner than the timeout.
#[cfg(target_os = "windows")]
pub fn capture_region() -> Result<Option<RgbaImage>> {
    use std::time::{Duration, Instant};
    let mut clip = arboard::Clipboard::new()?;
    let stale = clip.get_image().ok().map(|i| i.bytes.into_owned());
    std::process::Command::new("explorer.exe")
        .arg("ms-screenclip:")
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(300));
        let Ok(img) = clip.get_image() else { continue };
        if stale.as_deref() == Some(&*img.bytes) {
            continue;
        }
        let (w, h) = (img.width as u32, img.height as u32);
        return Ok(RgbaImage::from_raw(w, h, img.bytes.into_owned()));
    }
    Ok(None)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn capture_region() -> Result<Option<RgbaImage>> {
    Err(anyhow::anyhow!(
        "region capture is not supported on this platform yet"
    ))
}

/// Puts a PNG on the Wayland clipboard through `wl-copy` (wl-clipboard).
/// Wayland only lets a window set the clipboard while it has focus and a recent
/// key / click, and GPUI silently skips the write otherwise — which is the case
/// after a tray-started capture. `wl-copy` does not depend on our focus.
/// `false` when not on Wayland or `wl-copy` is not installed.
#[cfg(target_os = "linux")]
pub fn copy_png_with_wl_copy(png: &[u8]) -> bool {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return false;
    }
    let Ok(mut child) = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(png).is_ok());
    // wl-copy forks into the background to serve the selection once it has the
    // data; if the compositor never gives it focus it would wait forever, so
    // give up on it after a few seconds.
    std::thread::spawn(move || {
        for _ in 0..50 {
            if child.try_wait().is_ok_and(|s| s.is_some()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        _ = child.kill();
        _ = child.wait();
    });
    wrote
}

/// Stamps every stroke onto `img` (filled discs along each segment).
pub fn flatten(img: &mut RgbaImage, strokes: &[Stroke]) {
    for s in strokes {
        let r = (s.width / 2.).max(0.5);
        let color = Rgba(s.color);
        let mut prev: Option<(f32, f32)> = None;
        for &p in &s.points {
            let a = prev.unwrap_or(p);
            let steps = ((p.0 - a.0).hypot(p.1 - a.1) / (r * 0.5)).ceil().max(1.) as u32;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                stamp(img, a.0 + (p.0 - a.0) * t, a.1 + (p.1 - a.1) * t, r, color);
            }
            prev = Some(p);
        }
    }
}

fn stamp(img: &mut RgbaImage, cx: f32, cy: f32, r: f32, color: Rgba<u8>) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (x0, x1) = ((cx - r).floor().max(0.), (cx + r).ceil().min(w - 1.));
    let (y0, y1) = ((cy - r).floor().max(0.), (cy + r).ceil().min(h - 1.));
    let (mut y, x_start) = (y0, x0);
    while y <= y1 {
        let mut x = x_start;
        while x <= x1 {
            if (x - cx).powi(2) + (y - cy).powi(2) <= r * r {
                img.put_pixel(x as u32, y as u32, color);
            }
            x += 1.;
        }
        y += 1.;
    }
}

/// Crops to `rect` clamped to the image; `None` when nothing is left.
pub fn crop(img: &RgbaImage, rect: PxRect) -> Option<RgbaImage> {
    let x = rect.x.min(img.width());
    let y = rect.y.min(img.height());
    let w = rect.w.min(img.width() - x);
    let h = rect.h.min(img.height() - y);
    (w > 0 && h > 0).then(|| imageops::crop_imm(img, x, y, w, h).to_image())
}

pub fn to_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn flatten_draws_a_connected_line_and_clips_at_edges() {
        let mut img = blank(20, 20);
        let red = [255, 0, 0, 255];
        flatten(
            &mut img,
            &[Stroke {
                points: vec![(2., 10.), (18., 10.), (40., 10.)],
                color: red,
                width: 3.,
            }],
        );
        assert_eq!(img.get_pixel(2, 10).0, red);
        assert_eq!(img.get_pixel(10, 10).0, red, "gap between points");
        assert_eq!(
            img.get_pixel(19, 10).0,
            red,
            "reaches the edge, no panic past it"
        );
        assert_eq!(img.get_pixel(10, 3).0, [255, 255, 255, 255]);
    }

    #[test]
    fn crop_offsets_clamps_and_rejects_empty() {
        let mut img = blank(10, 10);
        img.put_pixel(4, 5, Rgba([1, 2, 3, 255]));
        let c = crop(
            &img,
            PxRect {
                x: 4,
                y: 5,
                w: 3,
                h: 2,
            },
        )
        .unwrap();
        assert_eq!((c.width(), c.height()), (3, 2));
        assert_eq!(c.get_pixel(0, 0).0, [1, 2, 3, 255]);
        let c = crop(
            &img,
            PxRect {
                x: 8,
                y: 8,
                w: 99,
                h: 99,
            },
        )
        .unwrap();
        assert_eq!((c.width(), c.height()), (2, 2));
        assert!(
            crop(
                &img,
                PxRect {
                    x: 10,
                    y: 0,
                    w: 5,
                    h: 5
                }
            )
            .is_none()
        );
    }

    #[test]
    fn png_round_trips() {
        let img = blank(3, 2);
        let back = image::load_from_memory(&to_png(&img).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(back, img);
    }
}
