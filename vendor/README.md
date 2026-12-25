# Vendored crates

## `gpui-base`

Copy of crates.io `gpui-base` 0.7.2 (the input / editor core under Kit), wired
by `[patch.crates-io]`. Drop it once upstream stops the blink on deactivation.

**Why:** the editor caret blinks with a 500 ms timer that notifies the view on
every toggle. Upstream only *starts* it when the window is activated and never
stops it when the window loses focus, so a background Isengard repainted the
whole window twice a second for as long as an editor held focus.

**Change:** `src/input/base/state.rs`, in the `observe_window_activation`
callback: an `else` branch calls `blink_cursor.stop(cx)`. Reactivation starts
it again (the existing branch).

## `gpui-component`

Patched copy of crates.io `gpui-component` 0.7.1 (wired by `[patch.crates-io]`
in the repo `Cargo.toml`). Drop the patch (and this folder) once upstream
includes the same fixes.

### Completion docs popover

**Why:** documentation pane used a fixed `.w(max_width)` and measured free
space with editor-relative `pos.x`, so with a sidebar the docs walked past the
window edge and clipped.

**Change:** `src/input/popovers/completion_menu.rs` — content-sized list+docs
(sidebar-aware max width; do not stretch to full remaining width), stack when
side-by-side would squeeze either pane, scroll docs at max 240px height.

### Native menus (macOS)

**Change:** `src/native_menu/mod.rs` — `NativeMenu::show` uses the drawn
`fallback::show` popup on macOS instead of the system NSMenu, so the editor
right-click menu matches the Kit terminal / tab menus. Windows is unchanged.

### Dialogs

**Why:** Isengard wants instant modals (no enter motion), no floating panel
shadow, and a dim overlay that does not fill transparent window-shadow padding
on Linux.

**Change:** `src/dialog/dialog.rs` — `ANIMATION_DURATION = 0`; no panel drop
shadow; host box sized/positioned to the CSD content frame.

### Rounded window frame

**Why:** with client-side decorations (GNOME / Wayland) Isengard's whole window
is a rounded frame with rounded cards inside; Kit drew a square frame (radius
constant 0, only top corners wired).

**Change:** `src/window_border.rs` — `frame_radius` (= `theme.radius_lg`, 0 when
maximized / fullscreen / tiled) rounds all four corners of the frame, which now
fills itself with `theme.title_bar`; `src/root.rs` — `Root::style` paints no
square surface background in client mode; `src/dialog/dialog.rs` — the dim
backdrop uses the same radius; `src/title_bar.rs` — the close button's hover
follows it; `frame_radius` is public so the app can round its flat title /
status bars' outer corners to match.

### Resize dividers

**Why:** Isengard's panels are rounded cards with a gap between them; Kit's 1px
divider hairline would run down the middle of that gap.

**Change:** `src/resizable.rs` — the hairline `bg` is transparent at rest (the
hover / drag pill is unchanged), so a divider is invisible until the pointer
engages it.

### Editor / Input context menu

**Change:** `Input` / `Editor::context_menu` receives the default Cut/Copy/…
menu so callers can append (editor adds Add Selection to Agent) without
rebuilding it.

### Tree context menu

**Change:** `src/tree.rs` — `Tree::context_menu`'s builder gets the menu's own
`&mut Context<PopupMenu>` (the entry is read from the `TreeState` first), so a
row menu can add submenus (`PopupMenu::submenu` needs that context). Used for
the file tree's **New ▸** menu. `PopupMenu::item_labels` lists a built menu's
items (submenus as `Parent/Child`) so UI tests can assert what a menu offers.

### Sticky tree folders

**Why:** in a long, deep explorer, scrolling hides the folder rows, so you
lose which folder the visible files belong to.

**Change:** `gpui-base/src/tree.rs` — `Tree::sticky(style, separator)` adds a
`UniformListDecoration` (`StickyFolders`) that re-renders the open ancestor
folders of the top row through the same item closure, pinned and pushed up at
the end of their subtree (`sticky_rows`, unit-tested). Clicks on a pin are
captured: select + scroll to the folder. `gpui-component/src/tree.rs` passes
`.sticky(..)` through; the file tree turns it on.

### Highlight size cap

**Why:** parsing has no size limit; a 20 MB SQL dump peaked at 2 GB, and glibc
kept the memory after the tab closed.

**Change:** `src/highlighter/input_adapter.rs` — above `MAX_HIGHLIGHT_BYTES`
(1 MiB, re-exported from `highlighter/mod.rs`) the pending parse is cancelled and
the tree and folds are dropped; back under it the text is parsed from scratch.
Tests are in that file. The published crate's other tests include files it does
not ship, so run them in a copy with those stubbed.
