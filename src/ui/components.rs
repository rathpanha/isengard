//! Small app-level compositions of GPUI Kit components that encode our design
//! rules (see docs/design.md). Use these instead of re-styling the same pattern.

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, dialog::Dialog, h_flex,
    notification::Notification,
};
use gpui_kit::*;

/// Typical dialog height used to estimate vertical centre. GPUI Kit only
/// exposes `Dialog::margin_top` (top edge), not true centre after layout.
const DIALOG_CENTER_HEIGHT: f32 = 180.;

/// Vertically centres a modal dialog. GPUI Kit defaults to `viewport/10` from
/// the top; call this on every `open_dialog` builder. Context menus stay
/// click-anchored — do not use this for those.
pub fn center_dialog(dialog: Dialog, window: &Window) -> Dialog {
    let h = window.viewport_size().height;
    // ponytail: Dialog only has margin_top; upgrade if Kit adds true centre.
    dialog.margin_top(((h - px(DIALOG_CENTER_HEIGHT)) / 2.).max(px(24.)))
}

/// Line segments per rounded corner cap; plenty for a 12px radius.
const CORNER_STEPS: usize = 16;

/// Repaints the area just outside each rounded corner of `bounds` in `frame`.
///
/// GPUI clips `overflow_hidden` content to a *rectangle*, so a child that paints
/// its own background (editor, tree, terminal, …) pokes out past a card's
/// rounded corner. This lays the surrounding colour back over those four
/// corner slivers: each is the radius×radius square minus the quarter disc.
fn paint_corner_caps(bounds: Bounds<Pixels>, radius: Pixels, frame: Hsla, window: &mut Window) {
    let r = f32::from(radius);
    let corners = [
        (bounds.left(), bounds.top(), 1., 1.),
        (bounds.right(), bounds.top(), -1., 1.),
        (bounds.right(), bounds.bottom(), -1., -1.),
        (bounds.left(), bounds.bottom(), 1., -1.),
    ];
    for (x, y, dx, dy) in corners {
        let mut cap = PathBuilder::fill();
        cap.move_to(point(x, y));
        for i in 0..=CORNER_STEPS {
            let a = std::f32::consts::FRAC_PI_2 * i as f32 / CORNER_STEPS as f32;
            cap.line_to(point(
                x + px(dx * r * (1. - a.sin())),
                y + px(dy * r * (1. - a.cos())),
            ));
        }
        cap.close();
        if let Ok(path) = cap.build() {
            window.paint_path(path, frame);
        }
    }
}

/// One panel of the window body as a rounded, bordered, lightly raised card
/// (sidebar, editor, terminal, agent panel, footer). The wrapper carries half
/// of `theme::PANEL_GAP` on every side, so two neighbouring cards sit a full
/// gap apart; the window body adds the other half at the window edge. Put it
/// inside the `resizable_panel()` — Kit's divider hairline then lies in the
/// gap (and is drawn transparent, see `vendor/README.md`).
///
/// The corners are repainted and the border redrawn on top of the content
/// (see [`paint_corner_caps`]), so nothing inside can overflow the curve.
pub fn panel_card(child: impl IntoElement, cx: &App) -> Div {
    let theme = cx.theme();
    let (radius, frame, border) = (theme.radius_lg, theme.title_bar, theme.border);
    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .p(px(crate::theme::PANEL_GAP / 2.))
        .child(
            div()
                .relative()
                .size_full()
                .min_w_0()
                .min_h_0()
                .child(
                    div()
                        .size_full()
                        .min_w_0()
                        .min_h_0()
                        // Keeps content off the border ring drawn below.
                        .p_px()
                        .overflow_hidden()
                        .rounded(radius)
                        .bg(theme.sidebar)
                        .shadow_sm()
                        .child(child),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            paint_corner_caps(bounds, radius, frame, window)
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .border_1()
                        .border_color(border),
                ),
        )
}

/// Success toast with icon + wrapping message.
///
/// Kit's typed `Notification::success` absolutely places the icon at
/// `top: 18px` (title-row layout), which misaligns short message-only toasts.
/// We skip `with_type` and lay out the row ourselves. Text must
/// `min_w_0` + `whitespace_normal` or Kit's toast `overflow_hidden` clips it.
pub fn notify_success(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    notify_with_icon(
        message,
        IconName::CircleCheck,
        |cx| cx.theme().success,
        window,
        cx,
    );
}

/// Error toast with icon + wrapping message. See [`notify_success`].
pub fn notify_error(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    notify_with_icon(
        message,
        IconName::CircleX,
        |cx| cx.theme().danger,
        window,
        cx,
    );
}

/// Attention toast (something is waiting on the user). See [`notify_success`].
pub fn notify_warning(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    notify_with_icon(
        message,
        IconName::TriangleAlert,
        |cx| cx.theme().warning,
        window,
        cx,
    );
}

fn notify_with_icon(
    message: impl Into<SharedString>,
    icon: IconName,
    color: fn(&App) -> Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let message: SharedString = message.into();
    window.push_notification(
        Notification::new().content(move |_, _, cx| {
            h_flex()
                .w_full()
                .items_start()
                .gap_2()
                .child(
                    // Optical align with the first text line (~14px sm + icon).
                    div()
                        .pt_0p5()
                        .child(Icon::new(icon.clone()).text_color(color(cx)).small()),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_sm()
                        .whitespace_normal()
                        .child(message.clone()),
                )
                .into_any_element()
        }),
        cx,
    );
}
