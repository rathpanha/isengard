//! Screenshot tool: status-bar menu (what to capture + delay), the capture
//! itself, and the editor dialog (pen / crop / copy). Pixel work lives in
//! `crate::screenshot`.
use super::java_panel::{menu_heading, menu_row};
use super::*;
use crate::screenshot::{self as shot, DisplayInfo, PxRect, Stroke, WindowInfo};
use gpui_kit::component::{
    Disableable as _, Icon, Sizable as _,
    dialog::DialogFooter,
    popover::{Popover, PopoverState},
};
use image::RgbaImage;

/// Seconds offered by the menu; `0` = capture right away.
const DELAYS: [u64; 4] = [0, 3, 5, 10];
/// Pen width in editor (screen) pixels; stored in image pixels via the fit scale.
const PEN_PX: f32 = 3.;
/// One fixed pen color (red); `flatten` needs raw bytes, so no theme lookup.
const PEN_RGBA: [u8; 4] = [0xE5, 0x39, 0x35, 0xFF];

#[derive(Clone, Copy)]
enum Target {
    Display(u32),
    Window(u32),
    /// Rectangle drawn in the OS's own selection UI.
    Region,
}

/// Menu + capture state on `IsengardApp`.
#[derive(Default)]
pub(super) struct ScreenshotState {
    open: bool,
    pub(super) delay: u64,
    /// Seconds left while a delayed capture is counting down.
    countdown: Option<u64>,
    displays: Vec<DisplayInfo>,
    windows: Vec<WindowInfo>,
    /// The pending capture; dropping it cancels the countdown.
    task: Option<Task<()>>,
}

impl IsengardApp {
    /// Status-bar camera: a popover (capture mode + delay), or a cancel
    /// button while a delayed capture counts down.
    pub(super) fn screenshot_button(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(n) = self.screenshot.countdown {
            return Button::new("status-screenshot-cancel")
                .ghost()
                .cursor_pointer()
                .small()
                .icon(LucideIcon::X)
                .label(format!("{n}"))
                .tooltip("Cancel screenshot")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.screenshot.task = None;
                    this.screenshot.countdown = None;
                    cx.notify();
                }))
                .into_any_element();
        }
        let app = cx.entity().downgrade();
        let delay = self.screenshot.delay;
        let displays = self.screenshot.displays.clone();
        let windows = self.screenshot.windows.clone();
        Popover::new("screenshot-menu")
            .anchor(Anchor::BottomLeft)
            .open(self.screenshot.open)
            .on_open_change(cx.listener(|this, open, window, cx| {
                this.screenshot.open = *open;
                if *open {
                    this.refresh_screenshot_targets(window, cx);
                }
                cx.notify();
            }))
            .trigger(
                Button::new("status-screenshot")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::Camera)
                    .tooltip("Screenshot"),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let popover = cx.weak_entity();
                let heading = |text: &'static str| menu_heading(text, cx);
                if !shot::supported() {
                    return v_flex().w(px(280.)).child(
                        div()
                            .px_2()
                            .py_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Screenshots are not supported on this platform yet."),
                    );
                }
                // Linux (Wayland) can't list other displays / windows; the portal
                // dialog picks the target instead.
                let lists_targets = !cfg!(target_os = "linux");
                // One capture row; closes the popover, then starts the capture.
                let row = |id: SharedString, icon: LucideIcon, label: String, target: Target| {
                    let (app, popover) = (app.clone(), popover.clone());
                    // `menu_row`, not a label `Button`: Kit centres button text.
                    menu_row(id, cx)
                        .child(Icon::new(icon).small())
                        .child(div().min_w_0().truncate().child(label))
                        .on_click(move |_, window, cx| {
                            if let Some(p) = popover.upgrade() {
                                p.update(cx, |p, cx| p.dismiss(window, cx));
                            }
                            _ = app.update(cx, |this, cx| {
                                this.start_screenshot(target, None, window, cx)
                            });
                        })
                        .test_support()
                };
                v_flex()
                    .w(px(300.))
                    .gap_1()
                    .when(shot::region_supported(), |col| {
                        col.child(heading("Region")).child(row(
                            "shot-region".into(),
                            LucideIcon::Scan,
                            if cfg!(target_os = "linux") {
                                "Choose with the system dialog".into()
                            } else {
                                "Draw a rectangle".into()
                            },
                            Target::Region,
                        ))
                    })
                    .when(lists_targets, |col| {
                        col.child(heading("Display"))
                            .children(displays.iter().map(|d| {
                                row(
                                    format!("shot-display-{}", d.id).into(),
                                    LucideIcon::Monitor,
                                    d.label.clone(),
                                    Target::Display(d.id),
                                )
                            }))
                            .child(heading("Window"))
                            .child(
                                v_flex()
                                    .w_full()
                                    .items_start()
                                    .max_h(px(200.))
                                    .when(windows.len() > 6, |col| col.h(px(200.)))
                                    .overflow_y_scrollbar()
                                    .when(windows.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .px_2()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("No windows found"),
                                        )
                                    })
                                    .children(windows.iter().map(|w| {
                                        row(
                                            format!("shot-window-{}", w.id).into(),
                                            LucideIcon::AppWindow,
                                            w.label.clone(),
                                            Target::Window(w.id),
                                        )
                                    })),
                            )
                    })
                    .child(heading("Delay"))
                    .child(h_flex().gap_1().px_1().children(DELAYS.iter().map(|&secs| {
                        let app = app.clone();
                        Button::new(SharedString::from(format!("shot-delay-{secs}")))
                            .small()
                            .cursor_pointer()
                            .outline()
                            .selected(secs == delay)
                            .label(if secs == 0 {
                                "None".into()
                            } else {
                                format!("{secs}s")
                            })
                            .on_click(move |_, _, cx| {
                                _ = app.update(cx, |this, cx| {
                                    this.screenshot.delay = secs;
                                    cx.notify();
                                });
                            })
                    })))
            })
            .into_any_element()
    }

    /// Lists displays / windows off the UI thread (window enumeration can be slow).
    fn refresh_screenshot_targets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let (displays, windows) = cx
                .background_spawn(async { (shot::list_displays(), shot::list_windows()) })
                .await;
            this.update(cx, |this, cx| {
                this.screenshot.displays = displays.unwrap_or_default();
                this.screenshot.windows = windows.unwrap_or_default();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Counts down the chosen delay, captures off the UI thread, opens the editor.
    /// Region capture with the current delay (the tray's "Take Screenshot").
    pub(super) fn start_region_screenshot(
        &mut self,
        token: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_screenshot(Target::Region, token, window, cx);
    }

    fn start_screenshot(
        &mut self,
        target: Target,
        token: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        log::info!("screenshot: start ({})", target_name(target));
        let delay = self.screenshot.delay;
        self.screenshot.open = false;
        self.screenshot.task = Some(cx.spawn_in(window, async move |this, cx| {
            for left in (1..=delay).rev() {
                this.update(cx, |this, cx| {
                    this.screenshot.countdown = Some(left);
                    cx.notify();
                })
                .ok();
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
            this.update(cx, |this, cx| {
                this.screenshot.countdown = None;
                cx.notify();
            })
            .ok();
            // ponytail: fixed pause so the closed menu / countdown label are
            // repainted out of the shot; upgrade = wait for the next frame.
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let captured = cx
                .background_spawn(async move {
                    match target {
                        Target::Display(id) => shot::capture_display(id).map(Some),
                        Target::Window(id) => shot::capture_window(id).map(Some),
                        // Blocks while the OS selection UI is up; `None` = Esc.
                        Target::Region => shot::capture_region(),
                    }
                })
                .await;
            match &captured {
                Ok(Some(img)) => {
                    log::info!("screenshot: captured {}x{}", img.width(), img.height())
                }
                Ok(None) => log::info!("screenshot: cancelled"),
                Err(err) => log::warn!("screenshot: failed: {err:#}"),
            }
            this.update_in(cx, |this, window, cx| match captured {
                Ok(Some(img)) => {
                    // Started from the tray, the window may be behind others.
                    raise_window(window, token.as_deref(), cx);
                    this.open_screenshot_editor(img, window, cx);
                    screenshot_ready_alert(cx)
                }
                Ok(None) => {}
                Err(err) => notify_error(format!("Screenshot failed: {err:#}"), window, cx),
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn open_screenshot_editor(
        &mut self,
        img: RgbaImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp = window.viewport_size();
        let fit = (
            (f32::from(vp.width) - 140.).max(320.),
            (f32::from(vp.height) - 260.).max(240.),
        );
        let editor = cx.new(|_| ShotEditor::new(img, fit));
        let width = editor.read(cx).display_size().0.max(400.) + 48.;
        editor.update(cx, |e, cx| e.sync_clipboard(cx));
        notify_success("Screenshot copied to clipboard", window, cx);
        window.open_dialog(cx, move |dialog, _, _| {
            // Not `center_dialog`: it centres a ~180px dialog; this one is tall.
            dialog
                .title("Screenshot")
                .width(px(width))
                .margin_top(px(24.))
                .child(editor.clone())
                .footer(
                    DialogFooter::new()
                        .gap_2()
                        .child(
                            Button::new("shot-close")
                                .cursor_pointer()
                                .outline()
                                .label("Close")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child({
                            let editor = editor.clone();
                            Button::new("shot-copy")
                                .cursor_pointer()
                                .primary()
                                .icon(LucideIcon::Copy)
                                .label("Copy")
                                .on_click(move |_, window, cx| {
                                    editor.update(cx, |e, cx| e.copy(window, cx))
                                })
                        }),
                )
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    None,
    Pen,
    Crop,
}

/// The editor dialog body: image with a drawing / selection overlay.
struct ShotEditor {
    /// Pixels without strokes; strokes are stamped in only on crop / copy.
    base: RgbaImage,
    /// `base` as PNG for `img()`.
    shown: Arc<Image>,
    strokes: Vec<Stroke>,
    tool: Tool,
    /// Crop selection in image pixels: anchor + current corner.
    sel: Option<((f32, f32), (f32, f32))>,
    dragging: bool,
    /// Largest box the image may fill on screen.
    fit: (f32, f32),
    /// Overlay bounds from the last paint (window space) for mouse mapping.
    area: Rc<Cell<Bounds<Pixels>>>,
    /// Bumped on every clipboard write request; a finished encode only lands
    /// if no newer request exists.
    copy_gen: u64,
}

impl ShotEditor {
    fn new(base: RgbaImage, fit: (f32, f32)) -> Self {
        let shown = png_image(&base);
        Self {
            base,
            shown,
            strokes: Vec::new(),
            // Marking up is what the editor is mostly for: start drawing at once.
            tool: Tool::Pen,
            sel: None,
            dragging: false,
            fit,
            area: Rc::new(Cell::new(Bounds::default())),
            copy_gen: 0,
        }
    }

    /// Puts the current image (strokes included) on the clipboard. Called on
    /// capture and after every edit; the PNG encode of a full display is slow,
    /// so it runs off the UI thread.
    fn sync_clipboard(&mut self, cx: &mut Context<Self>) {
        self.copy_gen += 1;
        let (generation, img) = (self.copy_gen, self.flattened());
        cx.spawn(async move |this, cx| {
            let png = cx
                .background_executor()
                .spawn(async move { shot::to_png(&img) })
                .await;
            this.update(cx, |this, cx| {
                if this.copy_gen != generation {
                    return;
                }
                match png {
                    Ok(png) => copy_png(png, cx),
                    Err(err) => log::warn!("screenshot clipboard: {err:#}"),
                }
            })
            .ok();
        })
        .detach();
    }

    /// On-screen pixels per image pixel (never upscales).
    fn scale(&self) -> f32 {
        let (w, h) = (self.base.width() as f32, self.base.height() as f32);
        (self.fit.0 / w).min(self.fit.1 / h).min(1.)
    }

    fn display_size(&self) -> (f32, f32) {
        let s = self.scale();
        (self.base.width() as f32 * s, self.base.height() as f32 * s)
    }

    /// Window-space point → image pixels, clamped to the image.
    fn to_image(&self, p: Point<Pixels>) -> (f32, f32) {
        let (b, s) = (self.area.get(), self.scale());
        (
            (f32::from(p.x - b.origin.x) / s).clamp(0., self.base.width() as f32),
            (f32::from(p.y - b.origin.y) / s).clamp(0., self.base.height() as f32),
        )
    }

    fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = if self.tool == tool { Tool::None } else { tool };
        self.sel = None;
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        // A bare click leaves nothing behind (flatten would stamp a dot the
        // overlay never showed).
        if self.tool == Tool::Pen {
            if self.strokes.last().is_some_and(|s| s.points.len() < 2) {
                self.strokes.pop();
            } else {
                self.sync_clipboard(cx);
            }
        }
        if self.tool == Tool::Crop
            && self
                .sel
                .is_some_and(|(a, b)| (a.0 - b.0).abs() < 2. || (a.1 - b.1).abs() < 2.)
        {
            self.sel = None;
        }
        cx.notify();
    }

    /// Strokes stamped onto a copy of the base image.
    fn flattened(&self) -> RgbaImage {
        let mut img = self.base.clone();
        shot::flatten(&mut img, &self.strokes);
        img
    }

    fn apply_crop(&mut self, cx: &mut Context<Self>) {
        if let Some(((x0, y0), (x1, y1))) = self.sel.take() {
            let rect = PxRect {
                x: x0.min(x1) as u32,
                y: y0.min(y1) as u32,
                w: (x0 - x1).abs() as u32,
                h: (y0 - y1).abs() as u32,
            };
            // Strokes are baked in first, so they never need re-mapping.
            if let Some(cropped) = shot::crop(&self.flattened(), rect) {
                self.shown = png_image(&cropped);
                self.base = cropped;
                self.strokes.clear();
                self.sync_clipboard(cx);
            }
        }
        cx.notify();
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_crop(cx); // a selection still pending means "copy that part"
        self.copy_gen += 1; // supersede any background write still encoding
        match shot::to_png(&self.flattened()) {
            Ok(png) => {
                copy_png(png, cx);
                window.close_dialog(cx);
                notify_success("Screenshot copied to clipboard", window, cx);
            }
            Err(err) => notify_error(format!("Copy failed: {err:#}"), window, cx),
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tool_button = |id: &'static str, icon: LucideIcon, tip: &'static str, tool: Tool| {
            Button::new(id)
                .ghost()
                .cursor_pointer()
                .small()
                .icon(icon)
                .tooltip(tip)
                .selected(self.tool == tool)
                .on_click(cx.listener(move |this, _, _, cx| this.set_tool(tool, cx)))
        };
        h_flex()
            .w_full()
            .gap_1()
            .child(tool_button("shot-pen", LucideIcon::Pen, "Pen", Tool::Pen))
            .child(
                Button::new("shot-undo")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::Undo2)
                    .tooltip("Undo last stroke")
                    .disabled(self.strokes.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.strokes.pop();
                        this.sync_clipboard(cx);
                        cx.notify();
                    })),
            )
            .child(tool_button(
                "shot-crop",
                LucideIcon::Crop,
                "Crop",
                Tool::Crop,
            ))
            .when(self.sel.is_some(), |row| {
                row.child(
                    Button::new("shot-crop-apply")
                        .small()
                        .cursor_pointer()
                        .outline()
                        .label("Apply crop")
                        .on_click(cx.listener(|this, _, _, cx| this.apply_crop(cx))),
                )
            })
    }
}

fn png_image(img: &RgbaImage) -> Arc<Image> {
    // Encoding an in-memory RGBA buffer cannot fail; an empty PNG just shows nothing.
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        shot::to_png(img).unwrap_or_default(),
    ))
}

impl Render for ShotEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dw, dh) = self.display_size();
        let scale = self.scale();
        let tool = self.tool;
        let accent = cx.theme().info;
        let strokes = self.strokes.clone();
        let sel = self.sel;
        let area = self.area.clone();

        let overlay = div()
            .id("shot-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .when(tool != Tool::None, |d| d.cursor_crosshair())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let p = this.to_image(ev.position);
                    match this.tool {
                        Tool::Pen => this.strokes.push(Stroke {
                            points: vec![p],
                            color: PEN_RGBA,
                            width: PEN_PX / this.scale(),
                        }),
                        Tool::Crop => this.sel = Some((p, p)),
                        Tool::None => return,
                    }
                    this.dragging = true;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if !this.dragging {
                    return;
                }
                let p = this.to_image(ev.position);
                match this.tool {
                    Tool::Pen => {
                        if let Some(s) = this.strokes.last_mut() {
                            s.points.push(p);
                        }
                    }
                    Tool::Crop => {
                        if let Some((a, _)) = this.sel {
                            this.sel = Some((a, p));
                        }
                    }
                    Tool::None => {}
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
            )
            .child(
                canvas(
                    move |bounds, _, _| area.set(bounds),
                    move |bounds, _, window, _| {
                        let at = |(x, y): (f32, f32)| {
                            point(
                                bounds.origin.x + px(x * scale),
                                bounds.origin.y + px(y * scale),
                            )
                        };
                        for s in &strokes {
                            let mut pts = s.points.iter().map(|&p| at(p));
                            let mut path = PathBuilder::stroke(px(s.width * scale));
                            let Some(first) = pts.next() else { continue };
                            path.move_to(first);
                            pts.for_each(|p| path.line_to(p));
                            if let Ok(path) = path.build() {
                                let [r, g, b, _] = s.color;
                                window.paint_path(
                                    path,
                                    Hsla::from(rgb(u32::from_be_bytes([0, r, g, b]))),
                                );
                            }
                        }
                        if let Some((a, b)) = sel {
                            let r = Bounds::from_corners(at(a), at(b));
                            window.paint_quad(fill(r, accent.opacity(0.15)));
                            window.paint_quad(outline(r, accent, BorderStyle::Solid));
                        }
                    },
                )
                .size_full(),
            );

        v_flex()
            .gap_2()
            .items_center()
            .child(self.toolbar(cx))
            .child(
                div()
                    .relative()
                    .w(px(dw))
                    .h(px(dh))
                    .child(
                        img(self.shown.clone())
                            .w(px(dw))
                            .h(px(dh))
                            .object_fit(ObjectFit::Fill),
                    )
                    .child(overlay),
            )
    }
}

fn target_name(target: Target) -> &'static str {
    match target {
        Target::Display(_) => "display",
        Target::Window(_) => "window",
        Target::Region => "region",
    }
}

/// Puts a PNG on the clipboard. On Linux / Wayland `wl-copy` goes first (see
/// `shot::copy_png_with_wl_copy`); GPUI's own write follows and takes over
/// whenever the window is allowed to own the clipboard.
fn copy_png(png: Vec<u8>, cx: &mut App) {
    #[cfg(target_os = "linux")]
    if !shot::copy_png_with_wl_copy(&png) {
        log::info!("screenshot clipboard: wl-copy unavailable, using the app's own write");
    }
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
        ImageFormat::Png,
        png,
    )));
}

/// Wayland refuses to raise a window without an activation token. The tray
/// click's token normally gets the window up (`raise_window`); when it did not
/// (no token from the shell, or the compositor said no) the editor sits behind
/// other windows and looks like nothing happened, so a moment later, if no
/// Isengard window is focused, post a notification whose click carries a fresh
/// token (`notify::alert_and_raise`). Linux only; other platforms raise directly.
pub fn screenshot_ready_alert(cx: &App) {
    if !cfg!(target_os = "linux") {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(700))
            .await;
        cx.update(|cx| {
            crate::notify::alert_if_in_background(
                "Screenshot ready",
                "Copied to the clipboard. Click to open it in Isengard.",
                cx,
            )
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{ShotEditor, Tool};
    use image::RgbaImage;

    #[test]
    fn editor_opens_with_the_pen_selected() {
        let base = RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
        assert!(ShotEditor::new(base, (100., 100.)).tool == Tool::Pen);
    }
}
