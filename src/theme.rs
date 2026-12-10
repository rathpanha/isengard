use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use gpui_kit::component::highlighter::{HighlightTheme, HighlightThemeStyle};
use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::*;

use crate::config::AppConfig;

/// Family name of the bundled JetBrains Mono Nerd Font (typographic family, name ID 16).
pub const FONT_FAMILY: &str = "JetBrainsMono Nerd Font";

/// Corner radius of buttons, inputs, checkboxes, menus and every other control
/// (`Theme::radius`; Kit derives its smaller / larger tiers from it).
const RADIUS: f32 = 8.0;

/// Corner radius of large surfaces: dialogs, notifications and the panel cards
/// (`Theme::radius_lg`).
const RADIUS_LG: f32 = 12.0;

/// Space between adjacent panel cards, and between a card and the window edge.
/// Each panel wrapper carries half of it on every side (see
/// `ui::components::panel_card`); the window body carries the other half.
pub const PANEL_GAP: f32 = 4.0;

/// Base UI font size; the theme uses it as the rem size for the whole UI scale.
const UI_FONT_SIZE: f32 = 14.0;

/// Kit notification edge inset (matches `NotificationSettings` default).
const NOTIFICATION_EDGE: f32 = 16.0;

/// Approx. `StatusBar` height: `py_1` + xsmall (`h_5`) + top border. Used so
/// bottom-right toasts sit above the footer, not on top of it.
const STATUS_BAR_HEIGHT: f32 = 28.0;

/// Height of the app-menu row under the OS title bar on Windows / Linux.
pub const MENU_ROW_HEIGHT: f32 = 34.0;

/// Shared height for sidebar chrome, explorer/git toolbars, editor tab strip,
/// and Edit/Preview mode bar — keeps the two header bands aligned across the
/// sidebar | editor split. Matches Kit `Tab::large()` (36px).
pub const PANEL_HEADER_ROW_H: f32 = 36.0;

/// Agent composer Mode/Model/… band — one small-control row. Reserved even
/// before ACP options arrive so Ready does not shove the textarea up.
pub const AGENT_COMPOSER_CONFIG_ROW_H: f32 = 36.0;

fn load_highlight(name: &str, json: &str) -> Arc<HighlightTheme> {
    let style: HighlightThemeStyle =
        serde_json::from_str(json).unwrap_or_else(|err| panic!("{name} highlight theme: {err}"));
    Arc::new(HighlightTheme {
        name: name.into(),
        appearance: ThemeMode::Dark,
        style,
    })
}

/// Ayu Darker token colours for tree-sitter scopes (syntax only; GPL-3.0 asset).
fn ayu_darker_highlight() -> Arc<HighlightTheme> {
    static THEME: LazyLock<Arc<HighlightTheme>> = LazyLock::new(|| {
        load_highlight(
            "Ayu Darker",
            include_str!("../assets/themes/ayu-darker-highlight.json"),
        )
    });
    THEME.clone()
}

/// Registers the bundled fonts with GPUI's text system.
pub fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNerdFont-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNerdFont-Medium.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNerdFont-SemiBold.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNerdFont-Bold.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNerdFont-Italic.ttf"
        )),
    ];
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        log::error!("failed to load bundled fonts: {err:#}");
    }
}

/// Markdown / chat [`TextView`] style: Ayu Darker tokens (same as the editor)
/// on a muted gray code-block background.
pub fn text_view_style(cx: &App) -> TextViewStyle {
    let theme = cx.theme();
    TextViewStyle {
        highlight_theme: theme.highlight_theme.clone(),
        is_dark: true,
        code_block: StyleRefinement::default().bg(theme.muted),
        ..Default::default()
    }
}

/// Applies dark mode, the Nerd Font everywhere, the editor font size, and
/// rounded corners: every Kit component derives its radius from
/// `theme.radius` / `radius_lg`, so these two values round the whole app.
/// Editor/syntax colours use Ayu Darker. Editor + gutter backgrounds match
/// the file-tree sidebar (`theme.sidebar`) so the pane isn't a lighter
/// `input` grey.
pub fn apply(config: &AppConfig, window: Option<&mut Window>, cx: &mut App) {
    // `change` reloads the mode's theme config, so the overrides below must come after it.
    Theme::change(ThemeMode::Dark, window, cx);
    Theme::update(cx, |theme| {
        theme.font_family = FONT_FAMILY.into();
        theme.mono_font_family = FONT_FAMILY.into();
        theme.font_size = px(UI_FONT_SIZE);
        theme.mono_font_size = px(config.font_size);
        theme.radius = px(RADIUS);
        theme.radius_lg = px(RADIUS_LG);
        theme.notification.placement = Anchor::BottomRight;
        // Default bottom margin is only 16px — overlaps our status bar.
        theme.notification.margins.bottom = px(STATUS_BAR_HEIGHT + NOTIFICATION_EDGE);
        let mut highlight = (*ayu_darker_highlight()).clone();
        highlight.style.editor_background = Some(theme.sidebar);
        highlight.style.editor_gutter_background = Some(theme.sidebar);
        theme.highlight_theme = Arc::new(highlight);
    });
}

#[cfg(test)]
mod tests {
    // Don't `use super::*` / `gpui_kit::*` — gpui's `test` macro shadows `#[test]`.

    #[test]
    fn ayu_darker_highlight_parses() {
        let theme = super::ayu_darker_highlight();
        assert_eq!(theme.name, "Ayu Darker");
        assert!(theme.style.syntax.keyword.is_some());
        assert!(theme.style.syntax.string.is_some());
        assert!(theme.style.syntax.comment.is_some());
    }
}
