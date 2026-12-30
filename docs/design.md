# Design rules

These rules keep the UI consistent. They are requirements, not suggestions:
every new or changed UI must follow them, and any new pattern the user approves
must be added here in the same change. When a rule and existing code disagree,
fix the code (or ask the user before changing the rule).

History goes in [changelog.md](changelog.md) only — do not add a Changelog
section here.

## 1. Foundation

- **Components:** build UI from GPUI Kit components only. Don't hand-build a
  widget the library already has. When a pattern repeats, wrap it once in
  `src/ui/components.rs` and reuse it (see §4).
- **Shape — rounded cards:** corners are rounded everywhere, from one place.
  The theme sets `radius = 8` (buttons, inputs, checkboxes, switches, menus,
  popovers, list rows) and `radius_lg = 12` (dialogs, notifications, panel
  cards) in `src/theme.rs`; Kit derives every smaller / larger tier from them.
  Style a shape with `cx.theme().radius` / `radius_lg` (or `rounded_full()` for
  a dot), never a literal pixel radius, and never `rounded_none` — change the
  two constants to restyle the whole app.
- **Panel cards:** each panel of the window body (sidebar, editor, terminal,
  agent panel) is its own card: `components::panel_card` — `radius_lg`, a 1px
  `border`, `theme.sidebar` fill, `shadow_sm`, content clipped to the corners.
  Cards sit `theme::PANEL_GAP` (4px) apart and from the window edge, on the
  `theme.title_bar` surface the flat title bar and status bar use, so they read
  as inset panels on a frame. The title bar / menu row and the status bar are
  *not* cards: they stay flat, full-width bars. Wrap every new window-level panel in `panel_card`
  inside its `resizable_panel()`. The welcome page is a card too. Kit's
  divider hairline lies in the gap and is transparent at rest (vendored, see
  `vendor/README.md`); the hover / drag pill is the affordance. GPUI clips
  `overflow_hidden` content to a rectangle, so a child with its own background
  would poke out past the curve: `panel_card` repaints the four corner slivers
  in the frame colour and draws the 1px border on top of the content. Do not
  clip a card another way.
- **Rounded window (client-side decorations):** when the app draws its own frame
  (GNOME / Wayland) the frame is rounded too (`radius_lg`; square when
  maximized, fullscreen or tiled) with the cards nested inside, 4px in. GPUI
  clips to rectangles, so nothing inside may paint a square background at a
  window corner: in client mode the frame itself supplies the fill (vendored
  `window_border.rs`, `root.rs`), and `render()` paints no root / body
  background (`when(!client, …)`). The flat title bar and status bar paint their
  own background, so they round only their outer corners to `frame_radius`
  (`.rounded_t` / `.rounded_b`; the drawn close button's hover too) — a quad's
  own corner radius is honoured, unlike clipping its children. The dialog dim
  overlay follows the frame's radius. With OS decorations (server-side) the OS frame is square or
  rounded as the OS decides and the app paints the frame colour itself.
- **Font:** JetBrains Mono Nerd Font for everything — UI and editor
  (`theme::FONT_FAMILY`). UI base size 14px (the rem base), editor size from
  settings.
- **Color:** only semantic theme colors from `cx.theme()` — `foreground`,
  `muted_foreground`, `background`, `border`, `danger`, `sidebar`, … No raw
  hex/rgb in UI code. Opacity variations of a theme color are fine
  (e.g. `danger.opacity(0.15)`). Exceptions: the file tree uses Material Icon
  Theme SVGs with their upstream fill colours (see §5); the terminal ANSI
  16-colour table may keep documented defaults in `terminal::colors` (bg/fg/
  cursor mapped from `cx.theme()` where possible).
- **Dark only:** the app is dark mode permanently — no light theme, no toggle.
  Editor syntax colours come from `assets/themes/ayu-darker-highlight.json`
  (GPL-3.0); editor/gutter background is forced to `theme.sidebar` (same as the
  file tree). Markdown fenced code (agent chat, file preview) uses the same
  Ayu Darker highlight tokens on a `theme.muted` gray code-block background
  via `theme::text_view_style`.

## 2. Spacing

- Use GPUI's rem-based helpers (`gap_2`, `px_3`, `mr_2`, …), not `px(..)`,
  except for documented physical sizes.
- **Edge symmetry:** an element at the trailing edge of a container sits the
  same distance from that edge as the content at the leading edge. Example: the
  tab's close × is `mr_2` from the right border; the Material file icon lives
  inside the tab's padded content (not `Tab::prefix`) so Kit's 12px left pad
  insets it the same distance.
- Related controls in a row: `gap_3`; tightly grouped items (e.g. key caps):
  `gap_1`; sections on a page: `gap_8`.

## 3. Interaction states

- **Button / notification variants:** use Kit's semantic variants as shipped
  (`.primary()`, `.danger()`, `.ghost()`, `.link()`, `.outline()`, …) — no
  custom colours on buttons. Kit's destructive role is `.danger()` (there is
  no `.destructive()`).
  - **Icon-only dismiss / chrome** (tab ×, remove from recent, terminal × /
    minimize, sidebar toggle, tree New File/Folder): Kit's default `.ghost()`
    — no danger tint on the ×.
  - **In-flight async actions** (git Pull/Push/Commit/Refresh/discard, search
    while a scan runs, …): Spinner only on the control that started the work;
    siblings may `.disabled(true)` without `.loading()`. Kit only paints a
    spinner when the button already has an `.icon()` — label-only busy
    buttons must set a placeholder icon (e.g. `Loader`) while loading.
    Do **not** grey out with `.disabled(true)` alone for the acting control.
    Status text ("Searching…") does not replace a loading control when the
    control itself started the work.
  - **Choice dialogs** (`open_choice_dialog`): Cancel · secondary · primary —
    Cancel `.outline()`; discard secondary ("Don't Save", "Quit Without
    Saving") `.danger().outline()`; safe primary ("Save", "Save All")
    `.primary()`.
  - **Toasts:** `components::notify_success` / `notify_error` — custom
    content row (`h_flex` + `items_center`) because Kit's typed
    `Notification::success`/`error` absolutely places the icon at
    `top: 18px`, which does not vertically centre with one-line text.
- **Modal dialogs** sit in the middle of the window — wrap every
  `open_dialog` with `components::center_dialog`. Context menus stay
  click-anchored. Exception: the tall Screenshot editor dialog uses
  `margin_top(24)` instead (`center_dialog` centres a ~180 px dialog) and sizes
  its image to the window. **No enter/exit motion and no panel drop shadow on dialogs** (panel cards, §1, do have a light one). The
  dialog host is clipped to the Linux CSD content frame (not the full
  viewport) so the dim overlay cannot paint into the transparent
  window-shadow padding. Patch lives in `vendor/gpui-component`. Toasts keep
  their motion.
- **Pointer cursor** on everything clickable (buttons, tabs, tree/list rows,
  checkboxes, links); disabled items and plain text keep the default arrow,
  text areas the I-beam. GPUI Kit only does this itself for `link()`/`text()`
  buttons, so add `.cursor_pointer()` to every other clickable component
  (for list/tree rows and checkboxes: `.when(!disabled, |el|
  el.cursor_pointer())`). Shared components in `src/ui/components.rs`
  already include it. Buttons too: Kit replays the caller's style over its
  disabled style, so an unconditional `.cursor_pointer()` keeps the hand on a
  disabled button — always `.disabled(x).when(!x, |b| b.cursor_pointer())`.
- **Disabled color:** use Kit `.disabled()` (fg `muted_foreground` @ 0.5). Custom
  pieces Kit can't dim (Material SVGs, drawn Switch labels/icons, composer
  icons) use the same `muted_foreground` @ 0.5 / `opacity(0.5)`.
- **Tooltips** on every icon-only button, naming the action ("Close",
  "Remove from recent"). Kit's managed tooltip can stick if the trigger
  unmounts while a delayed show is in flight (or on keyboard close while
  hovered). Call `window.dismiss_tooltip(cx)` on any action that removes the
  hovered control: workspace switch, tab/terminal close, welcome recent
  remove/open, conflict Accept. Click paths also get a Kit-level hide +
  deferred re-hide (vendored `managed_tooltip`).

## 4. Shared components (`src/ui/components.rs`)

| Component | Use for |
| --- | --- |
| `center_dialog(dialog, window)` | Wrap every `open_dialog` builder so the modal sits in the middle of the window (GPUI Kit defaults to top ~10%). Not for context menus. |
| `panel_card(child, cx)` | Wrap each window-level panel (sidebar, editor, terminal, agent) in a rounded, bordered card with the panel gap around it (§1). Use inside `resizable_panel()`. |
| `notify_success` / `notify_error` / `notify_warning` | One-line toasts with icon + text vertically centred (workaround for Kit typed-notification icon layout). Warning = something waits on the user. |

Add a row here whenever a new shared component is created.

## 5. Patterns

- **Update dialogs** (`app/update.rs`): availability = markdown notes excerpt +
  "View release notes" link button; footer Skip this version · Later (both
  `.outline()`) · one `.primary()` whose label says what happens (Update now /
  Download update / Open release page). Download dialog is non-dismissable
  (no ×, overlay, or Esc) with a Kit `Progress` bar and Cancel. Package
  installs (RPM/DEB): **Install now** opens a masked sudo-password dialog and
  runs `sudo -S …` with live output (wrong password re-asks); Copy command /
  Open in terminal remain as fallbacks (command typed into a tab, not
  executed, so the user presses Enter and enters their own password).
  Self-installed / MacApp / WinExe paths swap in place and offer Restart —
  no sudo.

- **Required-setup dialog** (`app/bun.rs`, first launch without Bun): same
  non-dismissable rules as the download dialog (no ×, overlay or Esc), body text
  says what is installed and that it stays in Isengard's data folder; footer
  Quit (`.outline()`) · Install (`.primary()`, `loading` while downloading, label
  becomes Retry with a `danger` error line on failure). Use it only for a
  dependency the app cannot work without.

- **Dirty tabs:** unsaved buffer shows a 6px round dot in `theme.blue` before
  the close ×.
- **Panel header row height:** sidebar chrome (Explorer / Git / Search),
  explorer + git toolbars, editor tab strip, and Edit / Preview mode bar
  all use `theme::PANEL_HEADER_ROW_H` (36px, Kit `Tab::large()`). Two
  horizontal bands line up across the sidebar | editor split when a
  preview-capable tab is open.
- **Markdown / SVG preview:** `.md` and `.svg` tabs show an Edit / Preview
  `ButtonGroup` under the tab bar (`.outline().small()` — same size as
  conflict Accept Current / Incoming). Markdown preview uses
  `TextView::markdown`; SVG preview renders the buffer via
  `Image::from_bytes(Svg)` (live, including unsaved edits). Toggle also via
  View > Toggle Preview or `⌘⇧V` / `Ctrl+Shift+V` (disabled while the
  terminal has focus so paste keeps that chord). Distinct from **preview
  tabs** (italic, temporary).
- **Image preview:** raster images (png/jpg/gif/webp/…) open as a centred
  `img(path)` pane (no text editor). Status bar shows "Image". SVG is not in
  this list — it uses Edit/Preview above.
- **Preview tabs:** single-click a file in the tree → italic preview tab
  (only one; the next preview replaces it unless dirty, then it pins) and
  **keeps Tree focus** so Delete / F2 still hit the selection. Double-click
  the file or the tab, or edit the buffer → permanent and focus moves to the
  editor. File > Open File / CLI opens permanent (editor focused).
- **Editor context menu:** right-click in a text editor → Kit defaults
  (Cut/Copy/Paste/Select All, plus Go to Definition / Code Actions when
  available) plus **Add Selection to Agent** (same as `⌘L` / Edit menu).
  On Linux and macOS the drawn Kit popup (vendored `NativeMenu` fallback, not
  the system NSMenu) keeps editor focus so the selection highlight stays
  (gpui-base only paints selection while focused).
- **LSP Format / Rename:** Edit → **Format Document** (`⌘⇧I` / `Ctrl+Shift+I`);
  Edit → **Rename Symbol** (`F2` while the editor Input is focused — Tree
  keeps `F2` for path rename). Format-on-save defaults on
  (`config.json` `lsp.format_on_save`); disable there if unwanted.
  Formatters receive the tab's own indent (see **Indentation** below), not a fixed size.
- **Indentation:** each text tab detects its indent when opened (majority tabs,
  else the most common 2/4/8 space step), falling back to the effective
  `tab_size` (workspace `editor.tabSize`, default 2). The status bar right side
  shows `Spaces: N` / `Tab Size: N` between Ln/Col and the language; display only.
- **Terminal context menu:** right-click → Copy, Paste, **Add Selection to
  Agent** (`⌘L` / `Ctrl+L` with terminal focus attaches the selection as a
  `Terminal` snippet chip). Right-click does not clear the selection.
- **Tab context menu:** right-click a tab → Close, Close Others (disabled when
  only one tab), Close All. Dirty tabs get one Save All / Don't Save dialog
  for Close Others / Close All. Implemented as Kit `Tab`s in an `h_flex` (not
  `TabBar`) because `TabBar::children` requires bare `Tab` and cannot host
  `ContextMenu`.
- **Tab reorder:** drag a tab within its own strip (editor among editor;
  terminal among terminal). Drop target shows a left `drag_border`; trailing
  empty zone accepts a drop at the end. No cross-strip drag, no
  detach-to-window, no editor splits. Order persists via existing session
  save (`open_files` / terminal cwds).
- **Tree drag-to-move:** drag a file/folder row onto a folder row (file row →
  its parent; blank panel space → first root). Hovered target gets the
  `drop_target` bg; preview is icon + name. No drag for placeholder/create/
  rename rows or multi-root roots; self, own-subtree and same-folder drops
  are rejected via `can_drop` (no highlight). Instant, no confirm; name
  collision / fs error → toast.
  Folder rows expand/collapse on **click** (mouse-up), not mouse-down: the row's
  mouse-down selects + focuses and stops propagation so Kit's mouse-down toggle
  never runs, which keeps a drag from expanding the folder (`ToggleDir`).
  Multi-root: root rows are draggable too but only **reorder** (drop on another
  root = insert before it; blank space = last); a root can't be moved into a
  folder and a file can't reorder roots. No-op positions get no highlight. Every row consumes the drop (no `can_drop`):
  a refused drop is ignored inside the handler, so it can't fall through to the
  panel's blank-space handler or leave the hover painted.
- **Tree multi-select:** Ctrl/Cmd+click toggles a row (marked rows use the
  `ListItem` selected fill); a plain click clears. Dragging a marked row moves
  all marked rows (preview reads `N items`).
- **Tree cut / copy / paste:** row and blank-space context menus list Cut ·
  Copy · Paste (Paste disabled while the clipboard is empty; Cut disabled on a
  workspace root). `⌘X`/`⌘C`/`⌘V` act on the selection while the Tree has focus.
  The source row shows a trailing muted `xsmall` Lucide `Scissors` (cut; row also at 50% opacity) or `Copy` (copied) until pasted / replaced. No toast, no confirm; errors toast. A copy never overwrites (` copy` suffix).
- **File icons (tree + editor tabs + agent mentions):** full Material Icon
  Theme under `assets/icons/material/` (MIT; see its `LICENSE`) with
  associations from `assets/icons/material-icons.json`, via
  `file_tree::tree_icon`. Same helper for tree rows, open editor tabs, Agent
  `@` mention rows, and file/folder attachment chips in the composer and user
  bubbles (raster attaches stay as image thumbs). Render with `img()` so
  upstream fills survive — GPUI Kit `Icon`/`svg()` alpha-masks and re-tints.
  Do not replace Lucide for other UI chrome. `.java` files are the exception to
  the manifest: `file_tree::java_kind` sniffs the head of the file and shows our
  own IntelliJ-style circle icons (`assets/icons/java/`: class `C` blue,
  interface `I` green, enum `E` orange, record `R` teal, annotation `@` purple,
  exception ⚡ red); unreadable / no declaration falls back to the Material
  `java` glyph.
- **File tree sticky folders:** the expanded ancestors of the top visible row
  are pinned at the top, one row per level (max 8, at most half the viewport),
  rendered with the normal row (icon, git tint, guides) on an opaque
  `sidebar` fill and a 1px `sidebar_border` line under the last pin. A pin is
  pushed up by the row after its folder's subtree. Clicking a pin selects and
  scrolls to that folder (no toggle); the wheel still scrolls; right-click
  keeps the folder menu.
- **File tree indent guides:** vertical 1px lines in each ancestor column
  (`sidebar_border`) through every descendant row (including the last child),
  so a folder's rail runs the full height of its contents. Multi-root: col 0
  stops before the next workspace root (no line between roots). Each deeper
  level adds one `INDENT_COL`. Guide segments use a 1px vertical overlap;
  ListItem `py_0`/`px_0` so hover is full-bleed to the panel edge; row content
  keeps `px_3`. A narrow panel truncates labels instead of compressing the tree.
- **Scrolling popovers:** a Popover is auto-height, so `max_h` +
  `overflow_y_scrollbar` never overflows — the wrapper just grows. Once a list
  is long (LSP > 8, JDK > 9,
  agent chat history > 8) give it a definite `.h(…)` so
  it scrolls with a scrollbar.
- **Failed server:** the start-up status item turns into a ghost `Button`
  (danger `CircleAlert` + danger label `Java · <message> — Restart`, tooltip
  "Restart the Java language server"); clicking restarts. In the LSP popover a
  running / failed server row gets a ghost `RotateCw` before Remove.
- **Server start-up status:** a language server that reports its own progress
  (jdtls `language/status`) shows it on the **left** side of the status bar, after the sidebar toggle (the right side is crowded with Java buttons, and a changing label there pushes them around):
  Kit `Spinner` + `Java · 24% Importing project …` (status mark, no button —
  nothing started it), danger `CircleAlert` + message on error, absent when
  ready. Text is cut at 44 characters. When an import ends it says how as a mark
  on the sidebar strip's Java icon, not as text: success `Check`
  (`theme.success`) for 8 s, or danger `CircleX` (jdtls `ProjectStatus` ≠ OK)
  that stays until the next import starts; the button tooltip spells it out.
  This is what tells you a dependency change took. **Reload project** starts
  the language server itself when it is not running (a fresh start imports the workspace), and starts
  the same spinner at once and ends in the same mark (the request's result).
- **Background work (any language server):** standard LSP `$/progress`
  (the client advertises `window.workDoneProgress`) shows on the same left
  side, after the Java item: Kit `Spinner` + `<Server> · 40% Indexing · …`
  (newest task, `+N` when more run; jdtls' own import item above takes over its tasks while it spins).
  Absent when nothing runs; a task that goes quiet for 60 s stops showing.
  Any new background job should surface here or as a left-side status mark —
  never as a changing label on the right-hand buttons.
- **Reload project / Clean index…:** toolbar of the Maven / Gradle section headers —
  icon-only ghost `RotateCw` and `Trash` buttons with tooltips (Clean index asks first via a
  choice dialog: Cancel · **Clean & Restart** (danger outline) · Keep). Progress is the
  status-bar start-up item, not a button spinner. The panel stays open.
- **Java view loading:** follows the in-flight rule above — the control that
  started the work shows Kit's loading spinner (`.loading()`, buttons already
  have an icon): Play while starting, Restart while the old instance stops,
  Stop while stopping. Instance rows (status marks, like tool-call rows) use a
  `Spinner` in place of the green dot while starting / stopping. Starting
  ends on a readiness line or after 45 s; the panel does not grey anything out.
- **Service accordions:** a Java view row that owns children (a service
  and its running instances) is a custom accordion in the N Files pattern, not
  Kit `Accordion` (its title row toggles the item, but here the row's own click
  must not toggle, and `size_full` fights the scroll body). Row order: ghost
  `Play` button (the only start target and always the first item — the row
  itself is not clickable, so it has no hover fill or pointer), the service
  **name only** (no folder; truncates) with the muted summary on a second line, a small `Checkbox` with a tooltip,
  ghost `RotateCw` restart, ghost `CircleX` stop, and the ghost `ChevronRight`
  / `ChevronDown` toggle at the **far right**.
  Optional items (summary, stop, chevron) are simply absent on idle rows — no
  padding spacers. Children indent under the name, folded by default.
- **Status-bar text buttons (Spaces, RAM · CPU, JDK, Java "Restart"):** `.xsmall()`
  so the text is the same size as the plain `Ln, Col` / language labels. Keep
  the default foreground colour: the brighter text next to the muted labels is
  what tells the user the item is clickable. Do not mute it to match.
- **Docker view (sidebar):** a `PANEL_HEADER_ROW_H` header ("Containers" +
  ghost Start all `Play`, Stop all `CircleX`, Refresh), then rows under
  `menu_heading` project names. Row: 7px state dot (`success` running,
  `warning` paused / restarting, faded muted stopped), short name over muted
  `image · status`, one ghost Start **or** Stop button. The row is not clickable.
  In-flight: spinner on the clicked button; an "all" action disables the others.
- **Java view (sidebar):** Services above Maven / Gradle, in one scroll area.
  Each section has a `PANEL_HEADER_ROW_H` header: chevron + title button that
  folds it, then icon-only ghost tools with tooltips (the sidebar is 260px by
  default, too narrow for labelled buttons). Instance rows put port · memory ·
  CPU on a second line. Controls never shrink; names truncate. An open section's
  list ends in a `border_b`, so the next header has a line above it.
- **Menu rows (Java view / JDK / LSP):** rows are left-aligned full-width
  rows with a hover fill (`menu_row` in `app/render.rs`): optional icon, label
  (truncates), muted detail (module, `:port`), trailing ghost icon button
  (stop, delete). Kit's label-only `Button` centres its text, so do not use it
  for menu rows; keep `Button` for icon-only actions.
- **Compact folders:** a folder whose only entry is another (loaded) folder
  shares one row with it — `src/main`, and `co.istad.rathpanha.ecommerce.gateway`
  below a `java` / `kotlin` / `scala` / `groovy` source root (dots between
  identifier-like names, `/` otherwise). The row stands for the deepest folder
  (selection, rename, drop, git tint, expand state). A source root never merges
  with its child, and workspace roots never compact. Opening a folder also opens
  its single child folder so the chain is known; a sibling or file appearing
  splits the row on the next refresh.
- **Gitignored entries:** still listed; icon + label at 60% opacity (not
  hidden). Matched via `ignore` + each root's `.gitignore` tree.
- **Title bar:** the OS's own title bar on every platform (`open_main_window`
  asks for `WindowDecorations::Server` and a non-transparent native bar; the
  title follows `window_title()`). macOS keeps its menus in the system menu
  bar and draws nothing of its own; Windows / Linux add a flat menu row
  (`app-menu-row`, `theme::MENU_ROW_HEIGHT`) with the `AppMenuBar` under it. A Wayland compositor with no
  server-side decorations (GNOME) makes GPUI fall back to client-side ones;
  then Kit's `TitleBar` draws the caption buttons around the same menu
  (`render_title_bar`), flat, with its top corners (and the close button's hover)
  following the rounded window frame. Run with `WAYLAND_DISPLAY=` unset (XWayland)
  on GNOME to get the real native bar. No theme toggle (dark only).
- **Keyboard shortcut hints:** one `Kbd` key cap per key with `gap_1`
  (`⌘` `O`, `Ctrl` `O`) — see `welcome::shortcut_keys`. Never a single cap with
  the keys run together.
- **Empty states:** don't show chrome that has nothing to say. The file tree
  only while a folder is open and the sidebar is not minimized; the welcome
  screen replaces the workspace when nothing is open; the terminal panel is
  omitted entirely when minimized (no empty strip). Status bar only while a
  folder/workspace is open (panel toggles; Ln·Col / language when a
  file tab is active) — not on welcome. Language servers: one status-bar
  `BrainCircuit` icon (badge from live servers). Popover lists only installed /
  remembered servers plus the active tab’s default (not every language). Row:
  status mark (fixed 7×7 round dot, `rounded_full()`; never a collapsed
  bar) + name; Download when not app-local, Trash when app-local. A system
  PATH binary must not hide Install after Remove. Status-bar `BrainCircuit`
  badge is the same dot (6px, painted by hand so it matches the other marks).
  Install downloads into the app data dir (not the user toolchain).
- **Bottom terminal panel:** Kit `v_resizable("editor-term-split")` under the
  **editor column only** (file tree stays full height in `main-split`); when
  the sidebar is hidden, under the full editor body. Requires an open
  folder/workspace (not available on welcome). Open/closed + height remembered
  in `config.terminal_visible` / `terminal_height` (default closed, 200px).
  Text selection: drag (double-click word, triple-click line); inverted
  fg/bg highlight. Copy/paste match OS terminals: macOS `⌘C` / `⌘V`;
  Linux/Windows `Ctrl+Shift+C` / `Ctrl+Shift+V` (plain `Ctrl+C` still goes
  to the PTY; `Ctrl+Shift+V` wins over Toggle Preview while the terminal is
  focused). Successful copy toasts "Copied". Hovering a URL shows a continuous
  underline clear of the glyphs (`font_size` + 5px) + pointer cursor;
  Ctrl/Cmd+click opens `http(s)://` / `www.` / OSC-8 links in the system
  browser. A Kit `Scrollbar` (16px, flush to the right edge of the terminal (`viewport_from_layout`: the handle's grid bounds stop short of the padding, so the overlay's own box is the viewport), fed by
  `TermScroll` over the scrollback) is on by default; `terminal_scrollbar`
  in `config.json` turns it off.
  Tabs are a **vertical list** on the right (default 168px, drag the divider to resize, 100–600px, kept while the app runs; `border_l`; title = folder
  name; drag to reorder, drop target is a top `drag_border`), under a small
  header with `Plus` (new) + `Minus` (minimize). Terminal fills the rest.
  Toggle (`Ctrl+\`` / status-bar) shows/hides without spawning; if no sessions
  yet, creates the first. **New Terminal** (`Ctrl+Shift+\`` / `Plus` / View menu)
  always spawns a tab. **Java projects** (build file at a workspace root, a
  service found by the scan, or any task tab) get a **Terminal | Services**
  switch in that header: Services lists tabs started from the Java view
  (services, `main` classes, Maven / Gradle tasks), Terminal everything else.
  Each side shows its own list and console and keeps its own selection. Text
  labels with counts from 280px of list width, icons with count tooltips
  below; the list's minimum is 150px while the switch shows. Starting or
  showing a task switches to Services, New Terminal to Terminal; a Restart
  leaves you in your shell. An empty side says "No terminals open" / "No
  services running"; the panel hides only when both are empty. Without the
  switch there is one list, as before. Multi-root: root picker only when creating a session
  (↑↓ / Enter / Cancel), not when un-minimizing. Tab cwds, visibility, and
  panel height are stored per workspace in `sessions` (shells respawn).
- **Agent panel (right):** Kit `h_resizable("agent-split-…")` around the
  whole workspace body, so the panel runs full height beside sidebar +
  editor + terminal. Only while a folder/workspace is open; omitted
  entirely when hidden (no empty strip). Width + visibility per workspace in
  `sessions` (default hidden, 380px). Toggle: status-bar `Bot` (`.selected`
  while shown), View > Toggle Agent Panel, `⌘⇧B` / `Ctrl+Shift+B`.
  Status-bar Sidebar / Terminal / Agent tooltips include the shortcut.
  Header `PanelRightClose` hides. Header: `PANEL_HEADER_ROW_H`, `border_b`, 7×7
  status dot (success ready, warning starting/working, danger failed,
  muted otherwise) + **session title** (active
  chat title, or `New chat`; no activity
  suffix — busy line is transcript-footer only) + muted/warning/danger
  `text_xs` context used/size (e.g. `53K / 200K`; `— / 200K` seeded on
  open/switch until ACP `usage_update`) +
  ghost `Plus` New Chat. When the agent advertises a Model option, ghost
  `SlidersHorizontal` **Agent settings** (Popover, TopRight,
  `overlay_closable(false)` + own outside-click dismiss that ignores clicks while a nested model menu is open): stacked
  rows `Label →` upward Popover selects. **Utility model** → Chat model /
  family (+ Version / Context when split, plus Fast / Context when
  advertised) — Improve / titles / Git Suggest (`agent.silent_model`; not
  an editor Preferences panel). **Subagent model** → Default / family
  (+ Version) — `agent.subagent_model` → `CLAUDE_CODE_SUBAGENT_MODEL` +
  `_FORCE=1` on Claude Agent launch; reconnects. ACP
  `Default (recommended)` folds into inherit (Chat model / Default), not
  listed twice. Chat-list rows append last-known used/size beside the
  relative time when available (process memory only).
  There is no agent picker: Claude is the only built-in agent, so the panel
  goes straight to Install / connect. A custom global `agent.command`
  replaces it.
  Under the header, an
  N Files-style accordion (not Kit Accordion — `size_full` steals transcript
  height): chevron + slim `5h` / `Week` `Progress` bars + trailing ghost `xsmall`
  `RefreshCw` button ("Refresh Usage", spins while fetching, does not toggle the accordion)
  (`theme.muted_foreground` <70%, `theme.warning` 70–90%, `theme.danger`
  ≥90%); expand overlays the transcript (`absolute` under the strip,
  `theme.sidebar` fill + `border_b` — does not push chat) with plan label
  (`Claude Pro` from OAuth `subscriptionType`), resets, optional Opus/Sonnet
  (no per-product breakdown section); hidden until data arrives.
  Background
  `theme.sidebar` like the other panels. Header also has a ghost
  `MessagesSquare` chat list (Popover, 300px): rows are Kit `ListItem`s —
  title (`text_sm`, truncated; first-prompt placeholder until a silent AI
  title runs after the first turn) over relative time (`text_xs` muted),
  active row `.selected`, ghost `Pencil` rename (dialog + `Input`; outline
  **Generate** runs a silent ACP turn on a **throwaway session** (open chat
  `session_id` and transcript untouched; does **not** set chat
  `turn_running` / Working…) for a title for **any** chat when Ready
  (uses the open transcript, a per-session cache from chats opened
  earlier, or loads that chat then generates) — Cancel outline · Generate
  outline · Rename primary). Generate keeps the dialog **open**: the button
  becomes a spinner ("Generating…"), the input is disabled and Rename is
  disabled until the title lands **in the input box**; the chat is renamed only
  when the user clicks Rename (Cancel mid-run aborts the silent turn; the
  automatic first-turn title still renames directly) + ghost
  `Trash` (confirm: Cancel outline · Delete danger); rows and New Chat
  disabled while a **user** turn runs (silent jobs do not lock history).
  Rename (and Generate / Improve / Git Suggest) stay enabled during a user
  turn — they are local or run on throwaway sessions beside it; only a
  Generate that must first *load* an unopened chat waits for idle.
  Empty list: muted "No chats in this workspace yet." Loading a saved chat
  shows Spinner + "Loading chat…" until the replay lands; reconnecting
  keeps the old transcript on screen.
  A background workspace's agent asking for approval raises a warning toast
  (`notify_warning`). Transcript in Kit
  `MessageScroller` (tail follow + jump-to-latest): user text in a
  `Secondary` `Bubble` aligned end as selectable `TextView` markdown (same
  selection as agent replies); agent replies as streamed
  `TextView` markdown (selectable); thoughts muted `text_xs` with a left
  `border_l_2` rule; tool calls as bordered rows (Lucide kind icon, title,
  muted path, right status: Kit `Spinner` while running, `Check` success,
  `CircleX` danger) — consecutive tools (e.g. shell execute) sit tight
  (`MessageScroller` row `pb_2`, tool entry `py_0p5` / card `py_0p5`, not
  section `pb_8`); nested Claude Agent/Explore subagents as bordered
  “Subagent” rows (title, optional description + live tool activity,
  Spinner / Check / warning) from ACP `subagent_update` + child-session
  traffic; footer activity prefers a running subagent’s title · tool;
  after a turn that changed files (git dirty delta since turn start —
  including shell create/edit/delete — and/or ACP write / Edit/Move/
  Delete tools), a full-width **N Files** strip for the latest turn is
  pinned on top of the composer / chat input (`border_t`, `px_3` like
  header/usage — not an inset card of its own; above Send, not under usage
  and not mid-transcript); starts collapsed; chevron expands; Material path
  icon + basename, green `+N` / red `-M`; row click opens one; Source Control
  discard drops matching paths from the strip; stored on
  `AgentChat.file_changes` and restored after ACP `session/load`); plan as
  7×7 status
  dots + text (done = muted + line-through);
  notices `text_xs` muted or danger. **Permission prompts
  are inline** on the tool row (not a modal — several can be open while
  updates keep streaming): options stacked full-width in a `v_flex`
  (never side-by-side wrap), `.small()` + `.w_full()`, allow-once
  `.primary()`, allow-always `.outline()`, reject `.danger().outline()`.
  (Auto mode is agent-side.)
  Composer: optional wrap-row of attachment chips
  (Material icon + basename / `file:n-m`, or 40×40 image thumbs — no leading
  `@` on chip text) with ghost `CircleX` remove — chips are from the Attach
  (`Paperclip`) button, paste, **drag-drop** onto the prompt (file-tree
  row, editor tab, or OS file explorer — `drop_target` highlight), or
  **`⌘L` / `Ctrl+L`** / Edit > Add Selection to Agent / editor or terminal
  right-click **Add Selection to Agent** (editor selection → `file:N-M`
  chip or whole file; terminal selection → `Terminal` snippet chip); never
  from `@` mentions; `@` in
  the textarea opens a slim bordered mention menu (`text_xs`, scrollable
  ~200px): empty `@` lists every root child except build/deps skips
  (`.git`, `node_modules`, `target`, …); typing fuzzy-filters (≤8 hits);
  ↑↓ move (scrolls selection into view); click/Enter replaces the `@query`
  with a Kit **inline token inside the prompt Textarea** (Material
  folder/file icon + basename, or a line-height image thumb — not a path
  string and not the paperclip chip row); send resolves those to ACP
  resource/image blocks; →/Tab dives (query gets a trailing `/` and lists
  that folder); empty `@` lists nested folders (not only top-level) plus
  root files; Esc closes. `/` at a word boundary opens the same-style
  menu for ACP `available_commands_update` (name + muted description;
  filter by name/description; Enter/click inserts `/name`, trailing space
  when the command takes free-text input; Esc closes; no menu until the
  agent advertises commands). `@` wins if both would match. Then auto-growing
  `Textarea` (Enter sends when the menu is closed, Shift+Enter newline;
  paste image / file paths become chips); then **two** composer strips:
  (1) session config row when ACP advertises options — each tap is ghost
  `.small()` with a Lucide icon + current value (tooltip = ACP option
  name): Mode icon follows the selection (`ShieldQuestionMark` Ask,
  `Sparkles` Auto, `ListTodo` Plan, `Pencil` code/accept-edits, else
  `Shield`); Model family `Cpu` (+ Version `Tag` when names parse, else
  one Model `Cpu` — not `Bot`, which is the panel/status toggle); Mode
  list omits Claude `auto` when the selected model is older than 4.6
  (agent still advertises it); Context `Maximize2` when size variants exist; Fast
  and the other options (below) are packed into **one** icon-only options
  dropdown (`SlidersHorizontal`, `Zap` while Fast is on; tooltip lists the
  current values; Popover upward with a `Zap` Fast `Switch` row, then per
  option a muted icon+name header and its `ListItem` choices; it stays open
  across picks) so the row fits a narrow panel. Settings' Utility row keeps
  the inline Fast `Switch` (Zap + Kit `Switch` labeled `Fast` (Zap / Opus Plan `ListTodo` icons and the
  drawn label use `theme.foreground` like Mode/Model, `muted_foreground` @ 0.5
  (same as a disabled ghost Button) while locked — label is not `Switch::label`, which stays bright)); **Opus Plan** (label) pinned
  right (`justify_between`) on **Claude only** when the Model select
  advertises `opusplan` / `opusplan[1m]` (or an “Opus Plan” name) —
  Switch-only (alias omitted from Model/family/version/context menus); on
  sets that alias (prefers `[1m]` if the prior model used 1M), remembers
  it in `agent_prefs`, and **hides** Model family / Version / flat Model /
  Context; Mode changes sync Model to the Switch (on → `opusplan`, off →
  remembered concrete id so `~/.claude/settings.json` `"model":"opusplan"`
  cannot take over); tooltip says Opus in Plan / Sonnet otherwise; off
  restores the model used before turning on (saved in
  `agent_prefs.model_before_opusplan`, so it survives restarts; an id the
  agent no longer offers falls back to the live model). Other
  agents keep the composer Model picker even if sticky prefs still say
  `opusplan` (do not apply that id; Utility model list is unrestricted);
  other options (inside the options dropdown) by ACP name with
  heuristic icons (`Brain` thought/effort, `Users` agent/persona, else
  `SlidersHorizontal`) — Popover upward, `ListItem`s,
  disabled while a turn runs or the session is not Ready;   Prefer
  `configOptions` over legacy `modes`. Composer Mode/Model/Version/Context
  Popovers use a capped list (`max_h` 240px; fixed `h` 240px when more than
  eight choices + `overflow_y_scroll` — not `overflow_y_scrollbar` alone,
  which fails to clamp under the band’s horizontal scroller) so long
  model catalogs scroll instead of stealing the wheel. Config band is always
  `AGENT_COMPOSER_CONFIG_ROW_H` (36px); left group scrolls horizontally
  (no wrap) so open/switch/first options do not change composer height;
  last options are kept across reconnect and not cleared when an open
  omits them. (2) action
  row: ghost `.small()` Attach (`Paperclip` — OS multi-file picker;
  folders via `@`) + muted hint (`Enter to send`, or `Enter to queue` /
  `N queued · Enter to queue` while busy) + ghost Improve
  (`PencilSparkles` — not Mode Auto's `Sparkles`) — silent ACP rewrite on a
  throwaway session (open chat untouched; while rewriting the Improve
  control becomes ghost `CircleX` “Cancel improve” and aborts only the
  silent session — never mounts chat Stop / never cancels the open turn;
  no transcript Working…; Suggest/title do not change Send/Stop); never
  auto-sends; strips `@` chips only for the rewrite request, then puts
  them back in front of the improved prose; paperclip chips untouched)
  left of primary Send (`ArrowUp`, label **Queue** while a **user** turn
  runs — Suggest does not force Queue; home Send may run while a silent
  job is in flight) and, while a **user** turn runs, a sibling
  `.danger()` Stop (solid square block, not Lucide stroke `Square`).
  Queued prompts stay out of the transcript until drained FIFO when the
  current user turn ends (cleared on disconnect / suspend) so the
  in-flight reply stays one bubble; while waiting they show in a bordered
  strip **under** the composer (muted header + one truncated line per
  item + ghost `CircleX` remove).
  Attachment chips bottom-align in the wrap row (file/folder chips share a
  baseline with taller image thumbs); ghost `CircleX` remove sits on the
  upper trailing corner of each chip/thumb (not inline in the flex row).
  Composer stays mounted while a
  transcript is shown / session is opening (Send disabled until Ready) so
  history does not jump when the agent finishes connecting. User bubbles
  show attachment refs the same way (Material icon + basename, or image
  thumb only — never Lucide Folder/File/Image, never a leading `@`). While a
  turn runs, a Kit `Spinner` + activity label sits at the bottom of the
  transcript pane (header title stays put), so a long chat still shows
  work in progress. Transcript
  `MessageScroller` keeps ~50% viewport bottom scroll space after the last
  row so longer sessions can sit mid-pane (not glued to the composer).
  Non-ready
  states are one centred column: Spinner + "Starting…"; not installed →
  primary Install (`Download`, loading while Bun installs the adapter) + danger error line;
  login → one button per agent login method (first primary, others outline)
  + outline Retry; failed → danger message + primary Retry.
- **One-row agent labels:** tool titles can be multi-line commands, and
  `truncate` still draws each newline. Flatten with `one_line` before a status
  line, tool card or group header; only a pending permission shows the full,
  wrapped command.
- **Tool-run card (agent chat):** 2+ consecutive tool calls, with any thoughts
  between them, render as one card instead of one bordered row each
  (`tool_run` / `render_tool_group` in `agent/panel.rs`; grouping is at render
  time — `entries` stay one per tool so scroller indices line up, later rows
  of a run are zero-height). Header = chevron + live tool title while one runs
  (else `N steps`) + one status mark (Spinner / `CircleX` danger if any failed
  / `Check`). Collapsed by default; click toggles; the card opens by itself
  while a member awaits permission so Allow / Deny are never hidden. Members
  show indented under the header with the normal tool rows. Leading and
  trailing thoughts, text, plans and notices end a run.
- **External file changes:** a clean open tab silently reloads when its file
  changes on disk; a tab with unsaved edits keeps them and shows one
  `notify_warning` ("<name> changed on disk — kept your unsaved edits"). The
  tree keeps every folder's expand state when it re-lists after a
  create/remove/rename. No dialogs, no auto-save.
- **Sidebar toggle:** file tree can be hidden while the workspace stays open.
  Width + visibility + which strip (Explorer / Source Control / Search / SSH / Java) are
  remembered per workspace in `sessions` (default 260px / visible /
  Explorer). Toggle via status-bar icon, View > Toggle Sidebar, or `⌘B` /
  `Ctrl+B`.
- **Project Search (sidebar):** left panel switches between Explorer (file
  tree), Search, Source Control, and SSH Hosts (same width — not a second
  column; SSH strip button is Lucide `Server`, rows are alias + muted
  `user@host:port`; row click edits the block in the editor, a trailing
  `SquareTerminal` ghost button connects). The Java strip button (`Coffee`, a
  square `.small()` ghost with a running dot top right and the sync mark bottom
  right) is present only when the workspace has builds, services or running
  Java tasks.
  Toggle via the sidebar top strip (`FolderTree` / `Search` / `GitBranch`,
  `.small()`), View > Explorer / Search / Source Control, Edit > Find in
  Files, or `⌘⇧F` / `Ctrl+Shift+F`. Query + case/word/regex (+ replace
  field) persist in `sessions`; the hit list is rebuilt on restore.
  Find + replace fields; toggles for case / whole word / regex (Lucide
  `CaseSensitive` / `WholeWord` / `Regex`). Results list: file headers
  (Material `tree_icon` + workspace-relative path) + match rows (`Ln` +
  line preview with the match span on `theme.warning` fill);
  click opens a preview tab, selects the hit, and fills every match in that
  file (`RangeDecoration`). Selecting non-empty text in an editor soft-fills
  other exact occurrences in that buffer (`accent` @ ~22% — distinct from
  search’s `warning` hits). Replace in File applies
  to the selected result's file; Replace All confirms first (choice dialog).
  Open editor buffers win over disk for search/replace; closed files write
  UTF-8 to disk. Honors `.gitignore` (even without a `.git` dir); skips
  binaries / media extensions / well-known build dirs (`node_modules`,
  `target`, …) / files >1 MiB. Caps at 10k matches / 2k files; UI paints at
  most 500 hit rows (shows truncated).
- **Source Control (sidebar):** strip order Explorer | Source Control |
  Search. Stacked flush sections (no cards) — one per unique Git worktree
  (shared `.git` → one section); bottom-border separators only *between*
  repos (none for a single repo or under the last). Per
  section: repo name + branch (narrow width: branch ellipsizes first,
  repo name stays full), outlined Pull / Push (`Pull (N)` /
  `Push (N)` when behind / ahead of upstream), commit `Textarea` in a
  pixel-height box (one line idle; auto height from content up to 6
  rows; bottom drag grip raises a floor through 20 rows — past the auto
  cap; taller content scrolls inside) + outlined icon Suggest + Commit
  (disabled while message empty or nothing selected), collapsible
  changes list with select-all +
  per-file checkboxes (default none selected; Commit / Suggest use
  selection only; `git add -- <paths>` then commit). Suggest is **one**
  `.small()` outline `PencilSparkles` whose compact Popover (~148px)
  lists **Generate** (`WandSparkles`, path-heuristic draft) then Claude
  (Material thumb). Disabled with no selection / busy / conflict
  lock (AI Suggest in one repo never disables other repos — jobs run
  concurrently, one per repo). Picking Claude while the Agent panel is not
  Ready shows the panel, starts it and queues Suggest until Ready (toast).
  Tooltips explain why. AI uses a one-shot throwaway ACP session — open
  chat `session_id` untouched and not marked busy; `.loading` on the
  PencilSparkles trigger while the turn runs; never auto-commits; AI
  failure toasts — no heuristic fallback.
  Change rows:
  checkbox + Material `tree_icon` + path, status letter on the right,
  ghost Open File + Undo discard (confirms). The change whose
  diff/conflict tab is active is highlighted (`ListItem::selected` +
  accent row fill) — separate from commit checkboxes. Discard-all on the
  changes header (confirms; `reset --hard` + `clean -fd`). Header Refresh
  is ghost icon-only. Pull is `--ff-only`. Click a change opens a
  **read-only** side-by-side preview tab (equal HEAD | Working Tree
  panes; locked scroll — the shorter pane is padded with empty bottom rows so
  both share one scroll extent; opens scrolled to the first change; deleted
  lines danger-fill / inserted success-fill; overview ruler ticks; not
  editable). System `git` on PATH; errors toast.
  Refresh on view open / workspace change / after actions / Refresh /
  agent worktree touches (`fs/write_text_file`, Edit/Delete tool done,
  end-of-turn shell file delta).
  **Conflicts:** detect in-progress merge / rebase / cherry-pick
  (`MERGE_HEAD` / rebase dirs / `CHERRY_PICK_HEAD`). Persistent status
  line under Pull·Push, e.g. `Merge in progress — 2 conflicts`
  (`theme.danger` while any `U`; `theme.warning` + `ready to commit`
  when the op remains but conflicts are cleared). Conflict rows sort
  first. Row click / Open open a read-only **Current | Incoming**
  side-by-side tab (index stages `:2:` / `:3:`; locked scroll; opens at
  the first change; deleted/inserted fills + overview ticks; resolved
  hunks mute). Each unresolved hunk shows an outlined **Accept** chip
  aligned with the text column of that hunk’s first line (conflict panes
  hide line numbers + folding; scroll-tracked overlay). Last hunk writes
  the merge + `git add`. Toolbar (`.small()`): status `N/M changes` +
  whole-file **Accept Current** / **Accept Incoming** (`checkout
  --ours|--theirs` + `add`). Accept lives in the editor only — not on
  panel change rows. After resolve, conflict tab closes; open worktree
  buffers reload. While an op is in progress or any `U` remains: disable
  Pull, Push, Discard, Discard all; Suggest disabled. Commit
  stays available for merges (selection → `git add` then commit) but
  **refuses** if any selected path still contains conflict markers
  (`<<<<<<<` / `=======` / `>>>>>>>`); Commit disabled during rebase /
  cherry-pick (continue from the terminal). Empty commit box seeds from
  `MERGE_MSG` when a merge starts. Not: Accept Both, abort buttons,
  persistent index staging, branch switch, stash, amend.
- **Notifications:** bottom-right (`theme.notification.placement =
  BottomRight` in `theme::apply`), with `margins.bottom` clearing the status
  bar (`STATUS_BAR_HEIGHT` + 16px edge). Don't set placement/margins per toast.
  Runtime failures that would otherwise only hit the log (dialog errors, PTY
  spawn, save/open failures, cancelled save during close/quit) use
  `notify_error` so the user sees why nothing happened.
- **Close Folder vs Close Workspace:** File menu label follows
  `Workspace::is_named_workspace()` (workspace file or multi-root →
  "Close Workspace"; single folder → "Close Folder"). Disabled on welcome
  with nothing open.
- **Links vs buttons:** navigation-like actions on the welcome screen
  (Open Folder, recent folders) are `Button::link()`; commands in dialogs are
  regular buttons with one `primary`.
- **Secondary text:** paths and hints use `muted_foreground` and a smaller
  size (`text_sm`/`text_xs`).
- **Workspaces:**
  - Naming: a single folder shows its name; a workspace file or several folders
    show `<name> (Workspace)` (`Untitled (Workspace)` before it is saved). Used
    for the window / title-bar title only (no duplicate label above the tree).
  - Workspace file `settings` overlay (workspace wins over user `config.json`,
    not written back): `editor.fontSize` / `font_size`, `editor.tabSize` /
    `tabSize` / `tab_size`, `editor.formatOnSave` / `format_on_save` /
    `lsp.format_on_save`. Other keys are preserved on save but ignored.
  - Session restore: reopening a folder or workspace (welcome recent, Open, or
    CLI) restores from `config.json` `sessions`: open tabs (cursor + scroll;
    dirty / untitled buffer text up to 512 KiB; Source Control diff/conflict
    previews when still dirty), expanded tree directories, left-strip panel
    (Explorer / Source Control / Search), Project Search query + toggles
    (results re-run), Source Control commit drafts / selections / box
    height, terminal panel layout (visible + height + tab cwds — fresh
    shells, no scrollback). Multi-root roots stay collapsed unless they were
    expanded when saved. Cold start still shows the welcome screen (by design).
  - Window geometry: `config.json` stores last window width/height/origin and
    maximized flag; launch opens with that frame (centered if no origin yet).
    Saved on close and debounced while resizing.
  - Multi-root tree: each root is a top-level item; a root missing on disk is
    shown disabled as `<name> (missing)` with a folder icon.
  - Git dirty tint (same palette as Source Control badges): file label
    `warning` for modify/rename/copy, `success` for untracked/added,
    `danger` for delete/conflict; folders use a roll-up (conflict >
    modify family > untracked). Updated whenever Git status reloads.
  - Actions on a tree item live in its right-click menu (`Tree::context_menu`):
    files — Reveal in File Manager, Rename, Delete; folders — New File…,
    New Folder…, Reveal, Rename, Delete; multi-root roots also get
    "Remove Folder from Workspace".
    Right-click empty space in the tree panel (not on a row) → New File /
    New Folder under the workspace root (single-root folder, or first
    root when multi). Mini toolbar at the top of the tree (`justify_between`,
    `border_b`, height `PANEL_HEADER_ROW_H`): left = folder / workspace
    `display_name` (`text_sm`, medium, truncated); right = ghost New File /
    New Folder icons (`assets::IconName::FilePlus` / `FolderPlus`,
    embedded via `icon_assets!` + `AppAssets` in `main.rs` — not in
    default Kit `Assets`). Creates in the selected directory (or
    parent of a selected file); with no selection, the first workspace
    root. Window title still shows the same name (plus ` (Workspace)` when
    named/multi-root).
    With the tree focused (`Tree` key context): `F2` renames; `Delete` /
    `Backspace` moves to the OS Trash (toast, no confirm). **Rename**,
    **New File**, and **New Folder** are inline in the tree (Kit `Input`
    on the row or a temporary create row; Enter/blur commits, Escape
    cancels; empty create name cancels).
- **Welcome "Start" actions:** two columns separated by a vertical
  `Separator` — left: Open Workspace…, New Workspace…; right: Open Folder…
  (`⌘O` / `Ctrl+O`), Open File…, New File (`⌘N` / `Ctrl+N` outside Agent).
  With the Agent composer focused, `⌘N` / `Ctrl+N` is New Chat (`Agent` key
  context); File → New File stays New File. File menu keeps
  the same order stacked (workspace group, separator, folder/file group).
  Distinct Kit icons: `LayoutDashboard`, `FolderClosed`, `FolderOpen`, `File`,
  `FileText`.
- **Menu actions vs focus:** Title-bar/`AppMenuBar` restores the prior
  focus then defers `dispatch_action`, then dismiss restores focus again.
  Explorer moves focus to the Tree (stable). Git left focus on the chrome
  button (ephemeral) — Close was dropped after paint. Fix: focus the app
  handle when opening Git; Close defers one tick; app-level `cx.on_action`
  fallbacks use a `WeakEntity<IsengardApp>` (window root is Kit `Root`,
  not the app).
- **Menus by state** (omit, don’t grey out — fewer dead options):
  - **Welcome (no folder):** no File menu (Isengard only). Open / New / Save
    / Close Tab / Edit / View actions are shortcut-only.
  - **Folder or workspace open:** File = Add Folder to Workspace…, Save
    Workspace As…, Close Folder / Close Workspace — nothing else.
- **New File:** opens an in-memory `Untitled-N` tab (welcome or workspace); no
  file on disk until Save. Save dialog defaults to the workspace target dir
  (tree selection, else active root). **Save As…** always picks a path
  (untitled → same as Save); on-disk tabs write a copy and rebind the tab,
  leaving the original file alone. Close tab / quit asks Save / Don't Save
  when dirty; quit (like switch) also offers Save Workspace… for an untitled
  multi-root workspace before the dirty-files dialog. Linux title-bar × runs
  the same quit confirmation as the WM close.
- **Workspaces before folders** wherever both appear (Start actions, recent
  lists, menus).
- **Recent lists:** one titled section per kind ("Recent workspaces", then
  "Recent folders"); a section is hidden when empty, and when all are empty
  a single "Recent" section says so. Rows: link-style name, muted parent path,
  ghost close × to remove.
- **Logo:** use `branding::LOGO_MARK` (block "I" + amber cursor) on the dark
  UI; never recolor or round it. Brand colors (logo only, not UI): tile
  `#0b0b0c`, mark `#ececec`, cursor `#f5a524`.
- **Slogan:** welcome subtitle and About / bundle blurb —
  "The already configured editor" (no settings-panel cosplay). About may add
  one short supporting line; don't invent a second tagline.
- **Config, not Preferences UI:** durable knobs (e.g. LSP enable/command)
  live in `config.json`. There is no in-app Open Config File action (no menu item, no shortcut);
  do not add a settings / preferences panel.

- Status-bar toggle buttons: active = info-blue icon (`theme.info`), never the gray `selected` fill.
