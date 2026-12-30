# Changelog

Newest first. Append **one** bullet per change here only — never duplicate in
status, architecture, or design. See [README.md](README.md).

- **2026-12-30** — Release prep v0.3.42: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.42.md` (Docker view, containers in RAM · CPU, Java sidebar view). Root README updated.
- **2026-12-30** — Running Docker containers now count in the RAM · CPU readout: a **Containers** group in the breakdown and in the footer total (`docker stats`, its own 5 s loop).
- **2026-12-30** — New **Docker** view in the sidebar: containers grouped by Compose project, Start / Stop per row, Start all / Stop all, through the `docker` CLI (native Engine on Linux). UI test `docker_view_starts_and_stops_one_or_all` (fake `docker`) and ignored real-engine test `real_engine_starts_and_stops`; driven in the app on a headless compositor.
- **2026-12-30** — Services, Maven and Gradle moved from three status-bar popovers into one **Java view** in the left sidebar (foldable sections, remembered per workspace). The status bar keeps the JDK item and import progress. Also cleared three clippy warnings (boxed `Prepared::Start` params, test module order, a unit `let`).
- **2026-12-28** — Release prep v0.3.41: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.41.md` (memory trim fix; carries the unpublished 0.3.40 changes, whose `check (macos-15)` job was never assigned a runner). Root README reviewed, no change needed.
- **2026-12-28** — Freed memory was still not returned: the trim waited for 512 MB above the first sample, and a window closed to the tray has no sampler. It now trims whenever the editor is over 512 MB, and after tabs or the last window close. Found on a live 0.3.39 process holding 180 MB of freed blocks.
- **2026-12-28** — Release prep v0.3.40: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.40.md` (Chat History scrolling, multi-line command display). Root README reviewed, no change needed.
- **2026-12-28** — Fixed a running multi-line command (heredoc) spilling over the agent panel and composer: `truncate` still draws explicit newlines, so the live status line grew to about 1000px. One-row agent labels are now flattened (`one_line`); a tool awaiting permission shows its whole command, wrapped. UI test `agent_running_multiline_command_keeps_the_status_line_one_row` (fake `"long"` prompt); driven in an isolated instance with a stand-in ACP agent.
- **2026-12-28** — Fixed the agent Chat History popup not scrolling, which left older chats unreachable: more than 8 chats now get a definite 360px height (the Popover scroll gotcha in `design.md`). UI test `long_chat_history_scrolls` failed before the fix and passes after it.
- **2026-12-25** — Release prep v0.3.39: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.39.md` (huge-file memory fix). Root README reviewed, no change needed.
- **2026-12-25** — Huge files no longer balloon the editor (11.6 GB reported; about 10.4 GB of it was memory freed by the syntax parser and kept by glibc). Highlighting stops above 1 MiB (vendored `input_adapter.rs`), and Linux builds `malloc_trim` when the editor is 512 MB over its starting size. `large_file_baseline` now prints memory: a generated 20 MB SQL dump went from 2.3 GB (not freed on close, 34 s to open) to a 220 MB peak and 0.2 s. Full suite (666) and highlighter tests pass; the debug app opened the dump and held 283 MB, its status bar and scrolling not looked at.
- **2026-12-24** — Release prep v0.3.38: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md`, notes in `docs/releases/v0.3.38.md` (carries the unpublished 0.3.36 / 0.3.37 changes). Release jobs `macos-build` and `macos` moved to `macos-15-intel` because arm64 hosted runners were never acquired (this, not an Intel runner, is also what stopped v0.3.36). Root README reviewed, no change needed.
- **2026-12-24** — Release prep v0.3.37: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.37.md` (shared build for Maven reactor services; also carries the v0.3.36 Services list, whose release never published because a hosted macOS Intel runner was not acquired). Root README: Java bullet updated.
- **2026-12-24** — Maven reactor services are built once and then started. Each service used to run its own `-am install`, so Start all ran them in parallel over the same `target/` folders (`cannot find symbol`, `NoSuchFileException`). Launches are now queued per reactor behind one Build tab (`TaskExited` gained `code` / `stopped`, and is also sent when a running task tab is closed). UI tests with a fake `mvnw` and the full suite (664) pass; with real Maven on a throwaway reactor the old parallel installs failed 1 of 9 (in `clean`), the new sequence ran 15 of 15. Not driven in the real window.
- **2026-12-24** — Release prep v0.3.36: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.36.md` (Terminal \| Services switch). Root README: Java bullet extended.
- **2026-12-24** — Terminal panel: Java projects get a **Terminal | Services** switch, so service / Maven / Gradle tabs no longer bury plain shells. UI tests `terminal_offers_no_services_switch_outside_java` and `services_have_their_own_terminal_list`; full suite (658) passes. Driven on Linux in an isolated instance (headless Mutter, stub `mvnw` services): switch, Start all, labels after widening, restart while in a shell, Stop all empty state, no switch in a plain folder. macOS and Windows not tried.
- **2026-12-23** — Release prep v0.3.35: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.35.md` (Maven multi-module service launch fixes), UI test `reactor_service_runs_spring_boot_and_does_not_package_itself`. Root README reviewed, no change needed.
- **2026-12-23** — Fixed two Maven reactor launch bugs from 2026-12-18. (1) Spring Boot was looked up in the root pom, so services declaring it only in their module ran via `exec:java`, dropping VM options and profiles; now `Service::launch` reads the module's build. (2) `-am install` also packaged the service itself, which failed on projects with an encrypting `package` plugin; it is now excluded (`-pl .,<m>,!<m>`). Unit tests pass; commands checked on a throwaway reactor (repeat start, sibling edit, `-Xmx` applied, module with nothing upstream). Not driven through the GUI.
- **2026-12-23** — Release prep v0.3.34: `Cargo.toml` / `Cargo.lock` bumped, `docs/status.md` header, notes in `docs/releases/v0.3.34.md` (Claude adapter update row in Agent settings, existing installs upgraded to adapter 0.119.2). Root README: Claude bullet extended.
- **2026-12-23** — Agent settings → "Claude adapter" row (one line like the model rows: label + one ghost button whose label is the version, then `Update to vX`, spinner while working; a ghost `RotateCw` resets to the bundled pin; errors in red under the row). The button's click asks npm for the newest `@agentclientprotocol/claude-agent-acp`, Clicking `Update to vX` swaps it in (`AgentPanel::update_adapter` → `upgrade_claude(version)`, same stage-and-swap as the pin upgrade) and reconnects; reset returns to the bundled pin. The choice is saved as `agent.claude_version` and synced to other panels; `claude_needs_upgrade` now upgrades only installs older than the target, so the start-up upgrade no longer reverts a user's newer adapter. Row hidden for custom agents, buttons disabled while a turn runs. Unit test `target_version_is_the_pin_unless_the_user_went_newer`, UI test `agent_settings_offers_a_newer_claude_adapter` (npm stubbed) and full suite (654) pass. Ignored `claude_adapter_updates_and_resets` ran for real against npm + Bun on Linux: pin 0.119.2 → 0.119.3-preview.2 → pin, `package.json` version changed each time, no `.upgrade` / `.old` left. npm's latest was equal to the pin, so the "newer available" path was only tested with a stub. The row and button clicks were not driven in the real window, and the Windows locked-folder case was not tried.
- **2026-12-23** — Claude Agent adapter pin 0.94.0 → 0.119.2 (bundled Claude Agent SDK 0.3.303 → 0.3.355), so the Model picker offers Opus 5.6 / Sonnet 5.6 / Fable 5.2. Before this, changing the pin did nothing for existing installs (install ran only when the adapter was missing); now `claude_needs_upgrade` / `upgrade_claude` (`acp/install.rs`, called from `AgentPanel::start`) upgrade on the next agent start, installing into `agents/.upgrade` and swapping it in, so a failed upgrade keeps the old adapter. Ignored `claude_adapter_installs_app_locally` now does a real ACP handshake with our client (crate 3.4.0 unchanged) and printed `opus` = "Opus 5.6"; ACP unit tests pass. Debug build on macOS upgraded the real 0.94.0 install to 0.119.2 with no staging folders left over; the Model picker was not looked at in the UI. Windows (folder locked while an adapter runs → upgrade fails, old kept) not tried.

- **2026-12-21** — Release prep v0.3.33: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.33.md` (tray picks go to the last-focused window, SSH "Connect with arguments"). Root README: tray paragraph updated.
- **2026-12-21** — Tray picks (Take Screenshot / Show / Check for Updates) with the tray-owner process windowless are forwarded to the window process focused last (`instance::forward_tray`, `Registration::touch` on focus) instead of opening a new window there. Build and unit tests (round trip) pass; not driven with two real instances.
- **2026-12-21** — Status bar: the text buttons (Spaces / Tab Size, RAM · CPU, Project JDK, the Java-server "Restart" error) were `.small()` (`text_sm`) next to `Ln, Col` and the language name at the bar's `text_xs`; they are now `.xsmall()`. Icon-only buttons (sidebar, LSP, Maven/Gradle, Services, terminal, agent) untouched. Checked in a screenshot of just the Isengard window (macOS): Spaces and RAM · CPU now match the Ln/Col size. JDK and Java-error buttons not seen (no Java project opened); button colour still differs (foreground vs the muted Ln/Col).
- **2026-12-21** — Release prep v0.3.32: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.32.md` (Bun 1.4.5 → 1.5.0). Root README reviewed, no change needed (names no Bun version).
- **2026-12-21** — Bun pin 1.4.5 → 1.5.0 (`bun_asset` in `lsp/install.rs`, architecture/status). 1.5 swapped in a built-in Prettier-compatible `bun fmt`; the flags `bun_fmt` passes (`--no-script --config-precedence=prefer-file --stdin-filepath --tab-width`) checked against real 1.5.0: width 2/4 honoured, `.prettierrc` still wins. Ignored network tests `bun_recipe_installs_a_working_bun` (downloads the pinned zip, asserts `1.5.0`) and `bun_add_ignores_a_parent_package_json` pass, as do the `bun_fmt` unit tests. macOS arm64 only; Linux libc-specific installs and Windows not tried, no adapter/LSP recipe installed with 1.5.0.
- **2026-12-18** — Release prep v0.3.31: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.31.md` (SSH Hosts sidebar, Maven reactor services, auto-import caret fix). Root README: Java bullet extended.
- **2026-12-18** — Auto-import completion: accepting it (Tab / Enter) no longer leaves the caret on the new `import` line; `accept_completion_with_imports` (`lsp/bridge.rs`) restores it after the inserted name. UI test `accepting_an_auto_import_keeps_the_caret_after_the_inserted_name` fails without the fix (caret 34 vs 54) and passes with it; full suite (648) passes. Not tried with a live jdtls.
- **2026-12-18** — Maven services in a reactor: Start / Restart ran `mvn spring-boot:run` inside the service's module only, so edits in sibling modules were ignored (they resolve from `~/.m2`). Now run from the reactor root as `mvn -pl <module> -am install -DskipTests && mvn -pl <module> <run>` (`java_tasks::reactor_module` / `Build::reactor_command`). Verified with a `/tmp` lib + app reactor (stale `ONE` vs fresh `TWO`) and unit tests; not driven through the GUI.
- **2026-12-17** — SSH Hosts sidebar strip (4th, Lucide `Server`): lists `~/.ssh/config` aliases (`src/ssh_hosts.rs`, `Include` + `Key=value` aware, wildcards skipped) and a row click opens the file with that alias's `Host` block selected for editing; a per-row terminal button runs `ssh <alias>` in a terminal tab (`src/app/ssh.rs`). `Server` added to `icon_assets!` — launching the real app logged `icons/server.svg` missing before that. Parser unit tests, asset test and UI test `ssh_sidebar_click_shows_the_host_block_and_connect_button_opens_ssh` pass; parser returns the 6 real aliases. App launches clean; the click was not driven in the real window (no input tooling).
- **2026-12-17** — Release prep v0.3.30: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.30.md` (sticky file-tree folders, composer options dropdown). Root README: two clauses added.
- **2026-12-17** — Agent composer: Fast, Effort and agent (and any other extra ACP option) are packed into one icon-only options dropdown (`render_options_menu` in `agent/panel.rs`) so the config row fits a narrow panel; it stays open across picks. Fast only appears when the agent advertises it — Claude's adapter drops it for models without fast support (Sonnet). Settings' Utility row keeps the inline Fast switch. UI test `custom_agent_config_shows_model_fast_context_effort` covers the dropdown, a pick, and Fast staying on screen with a 25-item agent list; full suite passes. Not seen in the real app (no input/screenshot tooling).
- **2026-12-17** — File tree: sticky folders. The open ancestors of the top visible row pin at the top (max 8, half the viewport), pushed up when their subtree ends; clicking a pin jumps to the folder. Implemented as a `UniformListDecoration` in vendored `gpui-base` `tree.rs` (`Tree::sticky`), passed through the vendored Kit `Tree`; off while an inline name input is open. Unit tests for the pin maths and a render test (pins drawn, click selects without collapsing) pass, plus the app suite. Not seen in the real app.
- **2026-12-16** — Release prep v0.3.29: v0.3.28 never published (macOS CI test `files_over_the_cap_are_not_tracked_for_a_turn` failed on `/var` vs `/private/var`); test fixed, version bumped, notes in `docs/releases/v0.3.29.md` (include all 0.3.28 changes).
- **2026-12-16** — Agent chat: fenced code blocks in agent replies get a copy button in the corner (`code_copy_button` in `agent/panel.rs` via `TextView::code_block_actions`; icon flips to a check for 1.5 s). `CodeBlock` is now re-exported from the vendored `gpui-component` `text` module. Build and tests (634) pass; the button was not clicked in the real app (no input/screenshot tooling here).
- **2026-12-16** — Agent chat: your own message bubble now shows exactly what you typed. It went through the Markdown renderer, so `1. do something` became an empty list item (only `1.` showed) and single newlines joined into one row. `literal_markdown` (`agent/panel.rs`) escapes punctuation, keeps line breaks and indentation; stored/sent text unchanged. Unit test `literal_markdown_tests` and the full suite (634) pass. Not run in the real app: no input/screenshot tooling on this Wayland machine, so the bubble itself was not looked at.
- **2026-12-16** — Release prep v0.3.28: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.28.md` (agent code-block copy button, literal user bubbles, memory / CPU passes, idle parked agent panels dropped on workspace switch). Root README: one clause added (copy button).
- **2026-12-16** — Idle parked agent panels are dropped on workspace switch (`app/agent.rs`, `AgentPanel::is_idle`), freeing their transcripts; coming back reloads the chat with `session/load` instead of `session/resume`. Test `agent_chats_belong_to_their_folder_and_survive_switching` now expects the load. Unsent composer drafts of a dropped panel are lost.
- **2026-12-16** — Memory / CPU pass 2. Caret blink stops while the window is in the background (`vendor/gpui-base`, one `else` branch); the watcher skip list is matched below the workspace root and now covers `build`, `out`, `.cache`, `coverage` (a root under `~/build/` still works; unit test); closing an image tab and replacing an SVG preview free GPUI's cached decode (the SVG image is reused across repaints); pasted agent images are shrunk to a 128 px PNG for the chip; the agent turn snapshot skips files over 1 MB; tree expand / collapse saves go through the 400 ms debounce; the usage breakdown is built only while its popover is open. Tried and dropped: sysinfo 0.40 (no switch to skip thread enumeration on Linux, so no gain). Not done: the per-render `is_app_local` stat (a time cache could leave the Install button stale).
- **2026-12-16** — Memory / CPU pass (no UI change). Idle: usage sampler slows to 10 s when the window is unfocused and repaints the app only when the footer text changes; LSP progress repaint timers coalesce; selection-match no longer copies the selection on every blink; watcher debounce is trailing (max 2 s), skips `.gradle` / `.idea` / `.turbo` / `.svelte-kit` / `.nuxt` / `.mypy_cache` / `.pytest_cache`, and wakes 1×/s instead of 5×/s; Source Control skips the rebuild when `git status` is unchanged. Per keystroke / frame: buffer copies use `text()` (Kit `value()` copies twice), diagnostics rope is an O(1) clone, diff and conflict tabs memoize the line diff (`git::diff_view`, `conflict_hunks_cached`), the file tree no longer `stat`s every row for `.gitignore`, `java_kind` re-stats at most every 2 s, terminal output merges queued PTY chunks per repaint. Memory: closed documents drop their stored diagnostics, the X11 window icon decodes `logo-512.png` (and nothing elsewhere), release profile `lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`. `cargo test` passes; see the report for measured numbers.
- **2026-12-15** — Release prep v0.3.27: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.27.md` (Windows Claude Agent install fix, Bun 1.4.5, dependency update). Root README reviewed: nothing user-visible to change. Vendored tooltip uses `with_placement` (the old `placement` is deprecated in the updated `gpui-base`).
- **2026-12-15** — Claude Agent still not installing on Windows (`ASUS 15`, bun 1.4.5: "installed", `node_modules` empty, only `.bun-cache` in the folder): reproduced on Linux with the real bun — a `package.json` in any parent folder captures `bun add` (installs there, reports success, target stays empty). `bun_install_with` now writes its own `package.json` into the folder first (`lsp/install.rs`; also covers the npm language servers). Ignored test `bun_add_ignores_a_parent_package_json` fails without the line and passes with it; `cargo test` 633 pass. Cause on the user's machine is inferred from the symptom, not confirmed there; Windows itself was not run.
- **2026-12-15** — Dependency update: `cargo update` (lockfile only; `gpui-kit` held at 0.7.1 because 0.7.3 needs `gpui-component` 0.7.3 and would silently drop the `vendor/gpui-component` patch). Pinned Bun 1.4.4 → 1.4.5 (`lsp/install.rs`); all six OS/arch zips exist upstream. `cargo test` passes (633); the ignored `bun_recipe_installs_a_working_bun` downloaded the real 1.4.5 and passed. The UI was not driven.
- **2026-12-15** — Release prep v0.3.26: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.26.md`. Root README updated (per-project tab size, New-menu icons, 2-space Java code, screenshot raise).
- **2026-12-15** — Claude Agent install: `bun add` runs inside the folder (no `--cwd`), a cache path with a space moves into it, a missing `dist/index.js` retries once with `--backend=copyfile`, and the final error carries bun's output, version and the folder listing (`acp/install.rs`, `lsp/install.rs`). Unit test and an ignored real-bun test under a path with a space pass on Linux; not run on Windows, so the `ASUS 15` failure is unconfirmed.
- **2026-12-15** — Fixes and editor features: editor right-click panic (state read inside the editor's own update; test `right_clicking_the_editor_does_not_panic`), one-pane diff for added / deleted files, coloured icons in the New menu (vendored `menu_element_labelled`), Java templates reindented (default 2), footer tab-size popover saved per project (`project_tab_sizes`). UI tests pass; the visual result was not looked at in a live window.
- **2026-12-15** — Tray screenshot raise: the tray click's xdg-activation token is read (`ksni::current_xdg_activation_token`) and carried to `raise_window`; macOS gets `orderFrontRegardless`, Windows a topmost toggle; the notification is a fallback only. Linux build and tests pass; the real tray click and the macOS / Windows code were not run.
- **2026-12-13** — Release prep v0.3.25: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.25.md` (failure sound with Agent / Terminal off switches, Linux "Screenshot ready" notification). Root README updated (terminal and screenshot bullets).
- **2026-12-13** — The graphify Claude Code hook-guard moved from the untracked `.claude/settings.local.json` (hardcoded `/home/rathpanha/.local/bin/graphify`, broke on macOS) to the tracked `.claude/settings.json` with `sh -c 'command -v graphify … || exit 0; exec graphify hook-guard …'`: found on `PATH`, silent no-op when graphify is missing. The local file is now `{}`. Checked: JSON valid; the command exits 0 with and without graphify on `PATH`, same output as the old absolute-path command. Not run on a Mac.
- **2026-12-13** — Linux: after a screenshot capture the editor could open behind other windows (Wayland ignores `activate_window` without a token), which looked like nothing happened. A "Screenshot ready" notification now follows (`screenshot_ready_alert`), whose click raises Isengard with the activation token; the helper moved from `agent/panel.rs` to `notify::alert_if_in_background` / `alert_and_raise`. Test `a_finished_screenshot_notifies_so_the_app_can_be_raised` passes (headless: no window is ever focused). Not run: a real portal capture and notification click (no input or screenshot tooling on this machine), so whether GNOME raises the window on click is unconfirmed.
- **2026-12-13** — The failure sound has an off switch in both places, default on: Agent settings popover (`agent.failure_sound`, `set_failure_sound`) and the terminal gear dialog, now titled "Terminal settings" (`terminal_failure_sound`, `save_terminal_failure_sound`; one shared flag reaches every tab, task watcher included). Tests `agent_failure_sound_can_be_turned_off`, `terminal_failure_sound_can_be_turned_off`, the task test's muted case and `failure_sound_is_on_by_default_and_remembers_off` pass, and each fails when its gate is removed. The terminal UI tests now use an empty `HOME` (a developer's own `~/.bashrc` had been hiding that a pasted line does not run). Not driven in the live window.
- **2026-12-11** — A failed command plays `command-failed.wav` (focused or not, debounced 1.5 s): Claude `Execute` tool calls that turn `Failed` live (`note_tool_failure`), task tabs that exit non-zero unless stopped (`watch_task_exit`), and shell tabs through `OSC 133` hooks (`terminal/integration.rs` + `shell_marks.rs`; bash on Linux, zsh, fish; Ctrl+C / 130 ignored). The agent-finished chime is unchanged. Tests pass: scanner unit tests, `bash_hooks_report_failed_commands` (real bash in a PTY), and three UI tests (`a_failed_agent_command_plays_the_failure_sound`, `a_task_that_exits_non_zero_plays_the_failure_sound`, `a_failed_shell_command_plays_the_failure_sound`; each fails when its hook is removed). The zsh / fish tests skip when the shell is missing and have not run (not installed on the dev machine); not run on macOS or Windows (PowerShell/cmd shell tabs get no hooks); not typed into the live window (no input automation on Wayland).
- **2026-12-11** — Release prep v0.3.24: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.24.md` (plan usage refresh button). Root README reviewed: nothing to change.
- **2026-12-11** — Agent: plan-usage strip gets a refresh icon button (also on the rate-limited note) that fetches on demand through `apply_limits_fetch` (`refresh_plan_limits`). Test `agent_usage_refresh_button_does_not_toggle_the_strip` passes; not driven in the live app (the fetch needs a real Claude login and no scripted GUI access).
- **2026-12-11** — Release prep v0.3.23: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.23.md` (Dock / tray New Window, reopen and wake of a tray-only process, window-less tray screenshot, Claude `cd` nudge). Root README updated (tray screenshot and several-windows bullets).

- **2026-12-11** — All platforms: a process alive only in the tray registers as windowless (`Registration::start_windowless`, `main.rs::park`) and a launch with no path wakes it (`wake_windowless`) instead of starting a second process; tray menu gains **New Window** (`Command::NewWindow`). Test `windowless_entry_carries_the_marker_and_answers`, clippy clean. Not driven: closing the last window and relaunching was not run in the live app (no scripted GUI access), and nothing ran on Windows / Linux.
- **2026-12-11** — macOS: Dock menu **New Window** (`NewWindow`, `open -n`), Dock click reopens a window when none is open (`on_reopen`, `MainMenuBar` global). Tray **Take Screenshot** with no window captures first and opens the window only afterwards (`screenshot_without_window`, `open_screenshot_on_active`). Claude sessions append a system-prompt line against `cd <workspace>` prefixes (session cwd was already right; `claude_session_meta(cwd)`). `cargo build` and the meta test pass; the app launched but Dock menu, Dock click, tray screenshot and the agent's behaviour were not driven (no assistive access for scripted GUI).

- **2026-12-10** — Release prep v0.3.22: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.22.md` (Cursor Agent and New Java Project… removed, Windows Claude install fix). Root README reviewed: the Cursor and New Java Project lines were already updated in those removals; nothing else to change.

- **2026-12-10** — Removed **New Java Project…** (welcome-page link, `NewJavaProject` action, dialog, `java_project::create_project`, and their tests) because project creation is not fully supported yet. Tree New ▸ Java type / package / module is unchanged. `cargo build` / `cargo test` run after the change; not looked at on screen.

- **2026-12-10** — Removed the Cursor Agent integration. Gone: the app-local Cursor CLI install, the Claude|Cursor first-open picker and header switch, `cursor/create_plan` plan card, the `parameterizedModelPicker` client flag and per-model Fast/Context cache, Cursor auto-allow of permissions, and the Cursor entry in Git Suggest (now Generate + Claude; it runs on whatever agent the panel has, and starts the panel if needed). Claude is the only built-in; custom `agent.command` agents still work. A saved `cursor-agent` workspace slot or global command now opens Claude (`registry::with_agent_slot`). Material `cursor` file icons stay (file-icon theme). `cargo build`, `clippy --all-targets` (only a pre-existing LSP warning) and `cargo test` (615 pass) are clean; new tests `legacy_cursor_agent_session_opens_claude`, `launch_for_workspace_resolves_slot_then_global`, `removed_cursor_slot_falls_back_to_claude`. The app was not driven on screen. Docs: README, architecture, status, design updated; `docs/releases/*` left as history.
- **2026-12-10** — Windows: Claude Agent install on a fresh machine still failed with "`claude-agent-acp` is missing under node_modules/.bin (found: nothing)" (bun exited 0 but left `.bin` empty). `claude_bin_in` no longer looks in `.bin`: it returns the package's own `dist/index.js`, which `run_on_bun` launches directly; the error now names that path and lists `node_modules`. Verified on macOS with a real `bun add` (`claude_adapter_installs_app_locally`, ignored); not run on Windows. The npm language-server installer still uses `.bin` shims.
- **2026-12-10** — Release prep v0.3.21: `Cargo.toml` / `Cargo.lock` bumped, notes in `docs/releases/v0.3.21.md` (rounded card UI, Services grouped by project with a collapsed Tests row, Start-button scan fix, Source Control select-all, screenshot Pen / `wl-copy`). Root README reviewed: nothing to change.
- **2026-12-10** — Services menu: test classes no longer bloat the list. A service in a test source set or module (`src/test`, `test/`, `tests/`, `it/`, `integrationTest`, `testFixtures`, a `*-test` module; `java_tasks::is_test_source`) is flagged `Service::test`, sorted after its project's mains, and hidden behind a collapsed per-project **Tests (N)** row; click it to expand and start them (a running one stays visible). Test services are left out of **Start all** and have no Start-all checkbox. `src/test` classes were skipped entirely before, so they could not be started at all. Tests `test_services_hide_behind_a_tests_row`, scan test extended. Not looked at on screen.
- **2026-12-10** — The Services menu groups services by project: a muted project-name heading (same style as the Maven / Gradle menu) above each project's services. A service's project is the outermost folder with a build file up to its workspace folder (`java_tasks::outermost_build_dir`, `Service::project`), so modules stay under their parent and sibling projects in one workspace folder get separate headings; the list is sorted by project first (`sort_services`). Tests `services_are_grouped_by_outermost_project`; the existing Services UI test still passes (play indices unchanged). Not looked at on screen.
- **2026-12-10** — Fix: a runnable class sometimes had no Start button in the Services menu because `scan_services` skipped it. It now reads non-UTF-8 sources (`java_tasks::read_source`, lossy), accepts any modifier order / `main (` / annotations (`java_tasks::has_main`, shared with the file tree's Run item), and skips `target` / `build` / `out` / `dist` only outside a `src` path (so a package named `build` is scanned). File-tree Run on a class the scan has not listed now reads the file and starts it instead of "try again". Tests `has_main_accepts_modifier_orders_and_rejects_instance_main`, `scan_finds_non_utf8_and_build_named_packages_but_not_output`. Not run in the live app (cause in your project unconfirmed).
- **2026-12-10** — Title bar and status bar are flat again (not cards); the rounded window frame stays. With client-side decorations they round only their outer corners to `frame_radius` (`TitleBar::rounded_t`, `StatusBar::rounded_b`, and the close button's hover in the vendored `title_bar.rs`), since GPUI honours a quad's own corner radius but clips children to a rectangle. Removed `TITLE_CARD_HEIGHT` / `TITLE_ROW_HEIGHT` / `FOOTER_HEIGHT`; the body pads all four sides again. Checked in a client-side capture: the four outer corner pixels are clear. Windows / macOS / your Wayland session not run.
- **2026-12-10** — Rounded window: with client-side decorations the whole window frame is rounded (`radius_lg`, square when maximized / fullscreen / tiled), concentric with the cards inside. Vendored Kit: `window_border.rs` `frame_radius` rounds all four corners and fills the frame with `title_bar`, `Root::style` no longer paints a square surface background in client mode, the dialog backdrop follows the radius. App: `render()` paints no root / body / title / footer background in client mode (GPUI clips to rectangles, so anything painting at a corner would show past the curve); the welcome page is a card. Checked in captures with client-side decorations forced under X11 (outer corner pixels are clear, four corners zoomed, welcome and a dialog); maximize / fullscreen / tiling and your Wayland session not run.
- **2026-12-10** — The title bar is a rounded card too: the drawn one (GNOME / Wayland, where there are no server-side decorations) keeps its caption buttons inside the card (Kit `TitleBar` with the card fill and no bottom rule; the corner caps cover the close button's square hover), and the menu row under an OS title bar is the same card. `theme::TITLE_ROW_HEIGHT`; body top padding only when there is no title row (macOS). Measured in both modes: 4px above and below the title card. Looked at in captures (client-side forced under X11 to match GNOME); not run on your Wayland session, macOS or Windows.
- **2026-12-10** — Card gap reduced from 6px to 4px (`theme::PANEL_GAP`). Measured from captures in both window modes (server-side, and client-side forced under X11 to match a GNOME / Wayland session): sidebar | editor, left and right edge, sidebar → footer, footer → window border and title bar → cards are each exactly 4px; a visible title-bar bottom rule above the top cards is the only thing that makes that edge look wider.
- **2026-12-10** — Fix: the gap above the footer card was 9px, not 6: the sidebar card's wrapper, the window body's bottom padding and the footer card's wrapper all added up. The body now pads only top and sides. Measured from a capture: sidebar | editor, sidebar → footer and footer → window bottom are each 6px.
- **2026-12-10** — Cards fixed and extended: a child with its own background poked out past each card's rounded corners (GPUI clips to a rectangle), so `panel_card` now repaints the four corner slivers in the frame colour and draws the border on top (`paint_corner_caps`); the status bar is a card too (`theme::FOOTER_HEIGHT`); and the window uses the OS's own title bar on every platform (`WindowDecorations::Server`, native non-transparent bar) with only a menu row under it on Windows / Linux (`app-menu-row`) and nothing on macOS. GNOME on Wayland has no server-side decorations (GPUI logs the fallback), so there Kit's `TitleBar` still draws; with `WAYLAND_DISPLAY=` unset (XWayland) the X11 window gets GNOME's own bar (frame extents 37px, title "ui-proj — Isengard" read back with `xprop`). Corner crops looked at before / after; macOS and Windows not run. Tests `native_title_bar_leaves_only_a_menu_row_on_windows_and_linux`.
- **2026-12-10** — Rounded, card-like UI replaces block style: `theme::apply` sets `radius` 8 / `radius_lg` 12 (was 0), which rounds every Kit component (buttons, inputs, checkboxes, switches, menus, popovers, dialogs, toasts); sidebar, editor, terminal and agent panel are each a `components::panel_card` (rounded, bordered, `shadow_sm`) `theme::PANEL_GAP` (6px) apart on the `theme.title_bar` surface; vendored Kit's resize hairline is transparent at rest; status / dirty / LSP marks are round dots. Design §1 rewritten. Checked on screen with an isolated debug build under XWayland (welcome, folder + tabs + terminal + agent panel, Source Control, a dialog with buttons); menus, popovers, toasts, the Switch and the screenshot editor were not looked at (no way to click).
- **2026-12-10** — Source Control: every change now starts selected (was none). `RepoSection.known` remembers files already seen, so a file you untick stays unticked on refresh and new files arrive ticked; a saved empty selection (the old default) restores as all selected. `merge_selection` in `git/panel.rs`. Tests `first_load_selects_every_change`, `refresh_keeps_unticked_files_unticked_and_selects_new_ones`, `refresh_drops_files_that_are_gone`, and `git_panel_selects_every_change_of_a_real_repo` (real `git init`; fails with the old default). Not looked at on screen.
- **2026-12-10** — The screenshot editor opens with the Pen already selected (click it again to turn it off). Test `editor_opens_with_the_pen_selected`; not looked at on screen.
- **2026-12-10** — Fix (not yet verified end to end): the screenshot's copy to the clipboard pasted nothing on Linux / Wayland. GPUI only sets the Wayland clipboard while the window has focus and a recent key / click, and skips the write silently otherwise (`gpui-pre-linux` `wayland/client.rs`), which is the case after a tray-started capture. Reproduced with a debug build fed a PNG through the capture path: after the capture the clipboard still held the old text. Both copy paths (`sync_clipboard`, Copy button) now go through `copy_png` in `app/screenshot.rs`, which on Wayland first pipes the PNG to `wl-copy --type image/png` (`shot::copy_png_with_wl_copy`, killed after 5 s if it never gets focus) and then does GPUI's own write. Needs wl-clipboard installed; without it nothing changes. A manual `wl-copy --type image/png` did put a PNG on the clipboard here; the end-to-end run after the change could not be completed because `wl-copy` / `wl-paste` began hanging in this session.
- **2026-12-09** — Release prep v0.3.20: fixes the tray vanishing when the last window closes and tray Take Screenshot only opening a window; README checked (tray bullet already describes this, no change); notes `docs/releases/v0.3.20.md`.
- **2026-12-09** — Fix: tray icon vanished with the last window, and tray Take Screenshot only opened a window. (1) The title-bar close button called `quit()` → `cx.quit()`, ending the process and its tray; it now goes through `confirm_close` and `quit()` closes just that window (`close_only`, `window_handle`), terminating its terminals, so the process stays while a tray exists and exits with the last window when none does. WM close also terminates terminals. (2) `main.rs` looked for a window whose root is `IsengardApp`, but windows hold Kit's `Root`, so no pick ever matched: each opened a new window and did nothing; picks now go through `app::run_tray_command_on_active` (the app's own window handle). Screenshot start / result / error are logged (`screenshot: …`). Verified with an isolated debug build driven over D-Bus (dbusmenu `Event`): Take Screenshot starts the capture in the existing window (no second window); after closing the window the process and tray item stayed on the bus and the next pick opened a window and started the capture. Tests `closing_the_window_removes_it_without_quitting_the_app`, `quit_from_the_menu_still_quits_after_a_cancelled_close`. The real close button and the portal picker itself were not clicked (no input driver; the picker waited for a person).
- **2026-12-09** — Release prep v0.3.19: New Java Project…, terminal scrollbar, tray that outlives the last window; README bullets (Java, tray) updated; notes `docs/releases/v0.3.19.md`.
- **2026-12-09** — Fix: New Java Project… did nothing when clicked. The action had only the global handler, which cannot open a window while the click is being dispatched; it now also has the root listener in `render.rs` like the other New / Open actions. The test now clicks the welcome button (it failed before the fix).
- **2026-12-09** — New Java Project…: welcome-page link / `NewJavaProject` action opens a dialog (Maven or Gradle, name, group, location) that writes a minimal buildable project (`java_project::create_project`, `app/java_project.rs`) and opens it. Verified: unit tests, headless dialog test `new_java_project_dialog_opens_toggles_tool_and_refuses_an_empty_name`, the generated Maven project built (`mvn package`) and ran on JDK 21, jdtls imported it (`ProjectStatus: OK`). **Gradle output not built** (no Gradle installed; download was refused) and the real window / Create click was not driven (no input driver on Wayland).
- **2026-12-09** — One tray icon across instances: `tray::claim` file lock; other instances retry every 5 s and take over when the owner quits. `cargo check` clean; two-instance run not completed.
- **2026-12-09** — Tray outlives the window: the tray is owned by `main.rs` (`start_tray`), quit mode switches to explicit when a tray exists, and a tray pick with no window opens a new one. `cargo check` clean; tray/headless behaviour not driven on screen (GNOME session, no click run).
- **2026-12-09** — Terminal scrollbar: Kit `Scrollbar` over the right edge of each terminal tab, driven by the scrollback (`TermScroll` in `terminal/view.rs`); on by default, `config.json` `terminal_scrollbar: false` hides it. Unit-tested handle (thumb position, drag → `display_offset`); not driven on screen.
- **2026-12-09** — Release prep v0.3.18: version bump, `docs/releases/v0.3.18.md`, README bullet for screenshots and the tray, `status.md` release line; carries the screenshot tool, Linux portal screenshot and system tray.
- **2026-12-09** — System tray: Take Screenshot (Region on every OS), Show, Open Folder…, Check for Updates…, Quit. New `src/tray.rs` (`tray-icon` on macOS / Windows, `ksni` on Linux) and `src/app/tray.rs`; a tray screenshot raises the window when the capture is ready. Windows Region = Snipping Tool (`ms-screenclip:`) + clipboard poll via `arboard`. Verified on Linux: tray item and menu labels read back over D-Bus, `cargo test` for `tray` / `screenshot`; Windows only type-checked in a scratch crate (`windres` missing for the full app), macOS not built, no menu click run.
- **2026-12-09** — Screenshot on Linux: the camera popover no longer says "not supported"; **Region → Choose with the system dialog** calls the xdg-desktop-portal Screenshot API (`ashpd`, already built for GPUI, no pipewire / clang) and opens the editor with the result (Esc / cancel opens nothing); Display and Window lists are hidden on Linux. `src/screenshot.rs`, `src/app/screenshot.rs`, `Cargo.toml`. Verified: `cargo test screenshot` passes and the Screenshot portal answers on GNOME / Wayland; the portal dialog was not driven by hand.
- **2026-12-07** — Screenshot tool: status-bar camera → Display / Window capture with a None / 3s / 5s / 10s delay, then an editor dialog with Pen, Undo and Crop, and a footer Copy next to Close; the image is auto-copied to the clipboard on capture and after every edit (Region → Draw a rectangle uses the OS's native selection UI, macOS `screencapture -i -s`, not a frozen shot + crop; Windows hides it). Menu rows reuse `menu_row` (left-aligned); macOS window list keeps only Dock-icon apps; icons `x`, `camera`, `crop`, `pen`, `monitor`, `app-window` are embedded via `icon_assets!` (not in Kit's default set). New `src/screenshot.rs` (`xcap` capture + `flatten` / `crop` / `to_png`, unit-tested) and `src/app/screenshot.rs`; `xcap` is macOS / Windows only (it links pipewire on Linux), Linux shows "not supported". Test `screenshot_menu_sets_delay_and_editor_copies_an_image`. Not run on screen: capture, pen / crop drags and the Screen Recording prompt were not exercised by hand; Windows not run.
- **2026-12-07** — Release prep v0.3.17: re-release of v0.3.15/v0.3.16 (neither published; the orphan-process test fixture used `setsid`, which macOS lacks, now Perl); adds manual macOS test workflow `test.yml`; same user-facing fixes; README checked (no change needed); notes `docs/releases/v0.3.17.md`.
- **2026-12-07** — Release prep v0.3.16: re-release of v0.3.15 (never published; macOS CI failed because the `process_running` test helper read `/proc`, now uses `ps`); same user-facing fixes; README checked (no change needed); notes `docs/releases/v0.3.16.md`.
- **2026-12-07** — Release prep v0.3.15: Java format-on-save corruption fix, generated code follows the editor indent, Stop/Restart ends the whole process tree; README checked (no change needed); notes `docs/releases/v0.3.15.md`.
- **2026-12-07** — Fix: saving a Java file after "Add constructor" cut and shifted the text (`message) {` → `message`, `super(status, mes`). Cause: Kit's `apply_lsp_edits` applies edits one after another, each against the text the previous one left, but jdtls' format answer is several edits that all refer to the original text. Edits now go through `lsp::bottom_up` at the three call sites in `app/lsp.rs` (format on save, Format Document, workspace edits; completion already sorted). Also: jdtls writes generated code with Eclipse's tabs (the quick fix inserted `\t`), so the editor showed 4-wide indents; inserted leading tabs now become the file's spaces (`lsp::tabs_to_spaces`, detected indent, else the configured `tab_size`, 2) unless the file uses hard tabs. Found with the real jdtls (`jdtls_baseline_generate_constructor_then_format`, ignored; prints the edits). Tests `several_format_edits_land_on_the_original_text` (fails without the fix), `a_generated_constructor_follows_the_editor_indent`, `bottom_up_*`, `inserted_tabs_become_spaces_only_at_line_starts`.
- **2026-12-07** — Fix: Stop / Restart left a Java process holding the port, so the next start hit "port already in use". Cause (partly my v0.3.14 Windows change): a task counted as ended when its **shell** exited, but the JVM under it was still shutting down; the 10 s Windows kill used `taskkill /T` from the already-dead `cmd` (finds no children); Unix had no kill at all after Ctrl+C; closing a tab skipped the kill once the task was "not running". Now Stop records the shell's whole process tree, the tab closes only when the shell and all of them are gone (cross-platform `watch_task_exit`, pty EOF no longer counts), leftovers are killed after 10 s per pid, and closing a tab / quitting kills the tree. New `resources::{descendants, alive}`, `pty::kill_pids`. Tests `stop_waits_for_the_children_and_then_kills_them`, `closing_the_tab_kills_what_the_service_left_behind`, `descendants_*`. Not fixed: an app run under the Gradle daemon (outside the tree). Windows not run.
- **2026-12-07** — Release prep v0.3.14: RAM / CPU footer readout, terminal shell setting, Windows Stop fix; README bullets updated; notes `docs/releases/v0.3.14.md`.
- **2026-12-07** — RAM / CPU readout: the footer always shows the total memory and CPU of Isengard plus everything it started (`1.9 GB · 14%`); clicking it lists the editor, language servers, agent, each service tab, and each plain terminal tab named by its biggest process (`web — node (next)`). Terminal tabs above 50 MB show `size · CPU`, and running services in the Run menu show the same. New `src/resources.rs` (`sysinfo` 0.31, already in the lock file via `zed-scap`): `Sampler` reads the process table every 2 s on a background thread, `attribute` splits it by process subtree (shell pid per tab, `LspClient::pid` per server, unclaimed children → Agent / Other). Linux lists threads as processes — they are filtered, or memory would be multiplied. A sample costs ~21 ms (292 processes, debug build). Tests `splits_the_tree_into_rows`, `matches_proc_for_a_process_tree`, `footer_shows_ram_and_cpu_with_a_breakdown`. Launched the app for 12 s (no panic); the footer itself was not looked at. Windows / macOS not run.
- **2026-12-07** — Terminal shell setting: a gear button at the left of the terminal header opens "Terminal shell" (`ChooseTerminalShell`): System default, shells found on the machine (`pty::available_shells`: `/etc/shells` + `$SHELL`; on Windows Git Bash, PowerShell 7, Windows PowerShell, cmd, WSL), or any path. Saved globally as `terminal_shell` in `config.json` (omitted when unset); a missing program falls back to the default (`pty::interactive_shell`). Applies to new interactive tabs only — services / Maven tasks keep `cmd /C` / the login shell. Git Bash starts with `--login -i`. Tests `configured_shell_runs_in_new_tab`, `interactive_shell_falls_back_when_missing_or_unset`, `terminal_shell_round_trips_and_is_omitted_when_unset`, `terminal_shell_dialog_saves_and_new_tabs_use_it`. Linux only; Windows detection compiled-checked not at all (cross build needs a resource compiler) and never run.
- **2026-12-07** — Windows Stop still hung after `y` and after the 10 s `taskkill`: ConPTY's output pipe never reaches EOF until the pseudo console is closed, so the panel never saw the service end (tab stayed "stopping", no restart). Task tabs now poll the shell with `PtySession::has_exited` every 300 ms (`TerminalPanel::watch_task_exit`); the force kill also kills the shell and closes the tab after 3 s regardless; `set_task_closed` is idempotent. The batch-job prompt is answered when it appears (reader task, first letter of `(Y/N)?`, any language) instead of three fixed-timer `y` writes. Test `batch_prompt_tests`. **Not run on Windows** (no machine here).
- **2026-12-05** — Release prep v0.3.13: git panel follows workspace folder order; notes `docs/releases/v0.3.13.md`.
- **2026-12-05** — Git panel order: `git::discover_repos` deduped repos through a `BTreeMap`, so sections were always sorted by path; it now keeps workspace folder order (first folder wins). Test `discover_repos_follows_folder_order`.
- **2026-12-05** — Release prep v0.3.12: large-file mode (no language server / indent guides over 256 KB); notes `docs/releases/v0.3.12.md`.
- **2026-12-05** — Large files: buffers over 256 KB (`document::LARGE_FILE_BYTES`; a 20k-line `pnpm-lock.yaml` is ~500 KB) open without a language server and without indent guides, skip the per-keystroke full-buffer copy for `did_change`, and show "Large file: language features off" in the status bar. Syntax highlighting stays (Kit already parses large buffers in the background). **The freeze itself was not reproduced:** `large_file_baseline` (ignored; `ISENGARD_LARGE_FILE=<path>`) opens a 15.7k-line lock file in ~26 ms and moves the cursor in ~3 ms headless, and the debug app showed no CPU spike on open; scrolling / typing in the real window was not driven (no input driver on Wayland here), so the language server is the suspect, not a confirmed cause. Test `large_file_threshold`.
- **2026-12-05** — Release prep v0.3.11: config.json merge across windows, in-app one-window-per-folder, vertical terminal tabs; README refreshed; notes `docs/releases/v0.3.11.md`.
- **2026-12-05** — README: "Why Isengard" now covers Java tooling, terminal / search / Source Control, and multi-window safety (it had not changed since 2026-10-30). `docs/README.md` has a new Releases rule: a release always reviews the root README.
- **2026-12-05** — Test: ignored `xproc_writer` in `config.rs` hammers one `config.json` from two processes (run by hand, see its doc comment); with the merge both keep all 150 chats, with a plain overwrite one loses them all.
- **2026-12-05** — Fix: agent chats (Claude and Cursor), unsaved text, layout and other settings vanished when several Isengard windows were open — each process rewrote the whole `config.json` from its start-up snapshot, so the last to save erased the others' changes. Save is now a locked three-way merge per key / per session and re-reads on workspace restore; Open Folder / Workspace inside the app raises a window that already has it. Tests `two_processes_keep_each_others_chats`, `stale_process_does_not_resurrect_removed_session`, `refresh_picks_up_other_process_changes` (in-process, not two real windows). Chats already dropped from the list are not restored (their Claude transcripts are still on disk).
- **2026-12-05** — Terminal panel: tabs are now a vertical list on the right (with New / Minimize above it) instead of a horizontal strip above the terminal. The list width is resizable by dragging its divider (Kit `h_resizable`). Layout only; compiled + clippy clean, not driven by hand.
- **2026-12-04** — Release prep v0.3.10: Java quick-fix menu, per-type Java file icons, Windows Stop fix; notes `docs/releases/v0.3.10.md`.
- **2026-12-04** — Windows: Stop on a service hung on "Terminate batch job (Y/N)?" (Ctrl+C reaches the task `.cmd` and `mvn.cmd`; typing `y` did not free it). Stop now answers the prompt itself and, after 10 s, kills the whole process tree with `taskkill /T /F`; closing a tab / quitting kills the tree too (before, only `cmd.exe` died and `java` kept the port). Not run on Windows; only the `taskkill` call was type-checked for the Windows target.
- **2026-12-04** — Quick fixes: "Add constructor…" failed with "code action has no edit or command" — jdtls code actions are handles into one request and any `didChange` (hover / completion send one) voids them; resolve now retries with a fresh request. New own action "Add public no-args constructor to <Super>" (`lsp/super_ctor.rs`, superclass located via go-to-definition). `jdtls_features` checks: stale handle, constructor fix across modules, super-ctor edit; unit tests in `super_ctor.rs`.
- **2026-12-04** — Quick fixes: the code-action request now carries the diagnostics for the cursor line (jdtls offers "Add constructor…" etc. only then; whole-line range, duplicate titles dropped). Shown as a context menu (`app/quick_fix.rs`, grouped with icons, ends in "Add to agent context") on `Alt+Enter`, the lightbulb over the line number of a problem line, and appended to the right-click menu there; Kit's popup untouched (no vendor changes). `Lightbulb` / `Code` icons registered in `icon_assets!`. `jdtls_features` gained a quick-fix check (constructor fix with diagnostics, none without). Tests `quick_fixes_sort_before_…`, `only_diagnostics_touching_the_cursor_are_sent`, `lightbulb_shows_on_the_cursor_line_of_a_reported_problem`, `code_action_popup_icons_are_embedded`. The menu itself was not driven by hand (no input driver on Wayland here).
- **2026-12-04** — File tree: `.java` files show per-type icons (class / interface / enum / record / annotation / exception) like IntelliJ instead of one Java glyph. Type is read from the file head (`file_tree/java_kind.rs`, cached by mtime); icons in `assets/icons/java/`. Tests `detects_each_kind`, `java_type_icons_are_embedded`.
- **2026-12-04** — Release prep v0.3.9: Windows Java task command fix; notes `docs/releases/v0.3.9.md`.
- **2026-12-04** — Windows: Java tasks / services failed with `…\installation\"" was unexpected at this time` because the command line was passed to `cmd /C` as one argument and the PTY layer escapes inner quotes as `\"`, which `cmd` does not read. The line now goes into a temp `.cmd` file (`windows_task_script`, UTF-8 via `chcp 65001`) that `cmd /C` runs. Not run on Windows.
- **2026-12-04** — Release prep v0.3.8: release workflow builds in parallel (separate `check` job for tests/clippy, per-architecture macOS build matrix, `macos` job only does `lipo` + sign + dmg via `PREBUILT_DIR`); notes `docs/releases/v0.3.8.md`.
- **2026-12-04** — Release prep v0.3.7: Include in Start all, Allow multiple instances in Run options, Windows `*.old` cleanup retry; notes `docs/releases/v0.3.7.md`.
- **2026-12-04** — Windows update: leftover `*.old` files were not removed because the single cleanup pass at launch ran while the old process still held them (and skipped non-exe/dll files). `cleanup_old_exe` now removes every `*.old` and retries in the background for a minute. Test `leftover_old_files_are_removed`; the locked-file retry is not run on Windows.
- **2026-12-04** — "Allow multiple instances" moved from the service row into the Run options dialog (gear), leaving "Include in Start all" as the row's only checkbox.
- **2026-12-04** — Services menu: per-service "Include in Start all" checkbox (`java_skip_start_all`, persisted per folder / workspace); a scrolling list now has right padding so the scrollbar no longer covers the checkboxes. Test `start_all_skips_services_unticked_in_the_menu`.
- **2026-12-04** — Release prep v0.3.6: Maven `clean` before tasks when jdtls left error-stub classes, bun `.exe` shims; notes `docs/releases/v0.3.6.md`.
- **2026-12-04** — Java: jdtls writes classes it could not compile (`throw new Error("Unresolved compilation problems")`) into `target/classes`; Maven called them up to date, so services died on start and `mvn install` packaged them. Maven tasks now scan the build for such classes (`java_tasks::has_error_stubs`) and run `clean` first, with a toast. Baseline test accepts `ISENGARD_MAVEN_SETTINGS` / `ISENGARD_MAVEN_REPO`.
- **2026-12-04** — Windows: Claude Agent install failed with "`claude-agent-acp` is missing under node_modules/.bin" because only `.cmd` was looked for and bun writes `.exe` shims; `claude_bin_in` and the npm LSP installer accept `.exe` / `.cmd` / bare, and the error lists what is in `.bin`. Not run on Windows.
- **2026-12-04** — Release prep v0.3.5: Windows terminal, installer and Claude Agent install fixes, language server stderr in errors; notes `docs/releases/v0.3.5.md`.
- **2026-12-04** — Language servers: stderr is piped to the log and its last lines are appended to the "language server exited" error (was `Stdio::null()`, so a jdtls that failed to start was silent). JDK paths no longer carry Windows' `\\?\` prefix (`jdk::real_path`). Tests `exit_error_carries_the_servers_stderr`, `verbatim_prefix_is_stripped`; real Windows jdtls failure still undiagnosed.
- **2026-12-04** — Windows: terminal stayed blank because `PtyWrite` events (replies to terminal queries such as the cursor-position request ConPTY sends at start-up) were dropped; `GpuiEventProxy::with_pty_writer` now writes them to the PTY. Verified with `cursor_position_query_is_answered_on_the_pty` (Linux); not run on Windows.
- **2026-12-04** — `install-windows.ps1` renames existing files to `*.old` before copying (was `Copy-Item` over them: failed with "vcruntime140.dll is being used by another process" when a process held the DLL). Not run on Windows.
- **2026-12-03** — Release prep v0.3.4: service environment variables; notes `docs/releases/v0.3.4.md`.
- **2026-12-03** — Effective environment is shown inline under the service's variable table (live, no button); the popup is gone.
- **2026-12-03** — Env variables: the preset is a placeholder template (`nacos_template`, no real values in source/tests); preview tags inherited / not-set needs; pre-launch warning for inherited-only names.
- **2026-12-03** — Service environment variables: global + per-service lists (`EnvVar`, `env_vars.rs`), editor in Run options / Global variables dialogs, `.env` import, effective preview, missing `${NAME}` warning, restart-required mark; passed via the spawn env (+ `ISENGARD_ENV_*` re-export past rc files); `config.json` saved 0600. Verified by `service_env_reaches_the_process_and_flags_restart` against a real login shell.
- **2026-12-03** — Release prep v0.3.3: no Eclipse metadata in the project tree; notes `docs/releases/v0.3.3.md`.
- **2026-12-03** — jdtls no longer writes `.project` / `.classpath` / `.factorypath` / `.settings/` into each module: `-Djava.import.generatesMetadataFilesAtProjectRoot=false` (a JVM property, not an LSP setting) via `JAVA_TOOL_OPTIONS`; they stay in its `-data` workspace. Verified with `jdtls_baseline` on a 2-module temp project (8 files → 0). Existing files must be deleted by hand.
- **2026-12-02** — Release prep v0.3.2: jdtls starts on opening a Java project, Reload project starts it when stopped; notes `docs/releases/v0.3.2.md`.
- **2026-12-02** — Opening a Java project starts jdtls right away (quiet, no toast) instead of waiting for a `.java` file; skipped under `cfg!(test)`. `start_java_server(announce, …)`.
- **2026-12-02** — Reload project starts jdtls when no `.java` file is open (was a "not running — open a Java file first" warning): `LspHost::start_server`, shared `prepare_server` / `spawn_lsp_start`.
- **2026-12-02** — Release prep v0.3.1: status-bar loading on the left (any server's `$/progress`, Java import), Maven / Gradle sync result mark, Reload project progress; file path removed from the footer; notes `docs/releases/v0.3.1.md`.
- **2026-12-01** — Release workflow: nfpm download retries and extracts from a file (a transient HTTP 618 truncated the piped download and failed the Linux job).
- **2026-12-01** — Fix `probe_shells_get_their_own_session` on macOS (no `ps -o sid=`): checks pgid == pid instead, with an undetached control.
- **2026-12-01** — Release prep v0.3.0: Java support (project tree, New ▸ menu, modules, move refactor, jdtls, run / services); notes `docs/releases/v0.3.0.md`.
- **2026-12-01** — Docs: Java support marked verified on Linux only (macOS / Windows untested).
- **2026-12-01** — Release prep: real-jdtls tests (`jdtls_baseline`, `jdtls_features`, `go_to_definition_with_real_jdtls`, recipe install) re-run green on Linux; test that a 0.2.10-era config without the Java session keys still loads.
- **2026-12-01** — Java project structure in the file tree: module / source-root / package folder icons, **New ▸** Java Class / Interface / Enum / Record / Annotation / Abstract Class / Exception / JUnit Test / Package / Maven·Gradle·Spring Boot Module and Spring templates, Run / Copy Qualified Name / Reload Project / Add as Maven Module on files, `package` + import fixing when `.java` files or package folders are moved or renamed, `target`/`build` dimmed.
- **2026-11-26** — Services menu: per-service run options (VM options in a wrapping text area, program arguments, active profiles) behind a gear button, applied to Spring Boot Maven / Gradle runs.
- **2026-11-26** — Maven settings…: per-workspace user settings file (`-s`) and local repository (`-Dmaven.repo.local`) applied to Maven runs and to jdtls.
- **2026-11-20** — Release prep v0.2.18 (Windows updater fix): version bump,
  `docs/releases/v0.2.18.md`, status release lines.
- **2026-11-20** — Windows updater: `Update failed: create …vcruntime140.dll …
  being used by another process (os error 32)`. The running app has the CRT
  DLLs loaded, so `install_windows_exe` now stages every zip file, renames each
  existing file to `<name>.old`, swaps, and rolls back on failure;
  `cleanup_old_exe` removes `*.exe.old` / `*.dll.old` at launch. An install
  already running the old updater must be reinstalled once by hand.
- **2026-11-20** — Release prep v0.2.17 (startup-path toast fix, Windows
  notifications): version bump, `docs/releases/v0.2.17.md`, status release lines.
- **2026-11-20** — Startup with a path argument: `open_folder` /
  `open_workspace_file` / `open_file` now run via `window.defer` (a bad path
  toasts, and toasts need the window Root that does not exist yet inside `new`).
- **2026-11-20** — Windows: agent-done notification (PowerShell toast + chime
  via `SoundPlayer`, `src/notify.rs`); untested on a real PC.
- **2026-11-19** — Release prep v0.2.16 (Windows startup panic fix): version
  bump, `docs/releases/v0.2.16.md`, status release lines.
- **2026-11-19** — Fix startup panic on PCs without Bun ("component window state
  is missing"): `check_bun_on_start` opened a dialog inside `IsengardApp::new`,
  before the window Root existed; now deferred with `window.defer`. This was the
  Windows "crashes on open, no error" bug (found via the v0.2.15 log).
- **2026-11-19** — Release prep v0.2.15 (Windows crash log; v0.2.14 never
  published — its Windows build failed to compile): version bump,
  `docs/releases/v0.2.15.md`, status release lines.
- **2026-11-19** — Windows: release builds log to
  `%LOCALAPPDATA%\isengard\isengard.log` and record panics with a backtrace
  (`init_logging` in `src/main.rs`), since the GUI-subsystem exe has no console
  and v0.2.13 crashed on open with no trace.
- **2026-11-14** — Docs: Java (IntelliJ-lite) roadmap with phases 0b–4 and the Java limitations added to Known issues / TODO.
- **2026-11-14** — Fix Go to Definition on JDK / Spring / Lombok types (jdtls needs `classFileContentsSupport`): their source now opens read-only from a cache; ignored real-window UI test `go_to_definition_with_real_jdtls`; LSP event pump polls under test.
- **2026-11-13** — Release prep v0.2.13 (Windows CRT DLLs beside exe): version
  bump, `docs/releases/v0.2.13.md`, status release lines.
- **2026-11-13** — Windows: revert `+crt-static` (v0.2.12 silent crash on open);
  ship `vcruntime140.dll` / `vcruntime140_1.dll` / `msvcp140.dll` in the zip and
  extract them on update (`package-windows.ps1`, `install_windows_exe`).
- **2026-11-13** — Release prep v0.2.12 (Windows static MSVC CRT): version bump,
  `docs/releases/v0.2.12.md`, status release lines.
- **2026-11-13** — Windows: link the MSVC CRT statically (`+crt-static`) so
  zip / `install-windows.ps1` / in-app updates work on clean PCs without
  `vcruntime140.dll` (`.cargo/config.toml`, `scripts/package-windows.ps1`).
  **Superseded by v0.2.13** — static CRT crashed on open with GPUI/D3D.
- **2026-11-13** — Release prep v0.2.11 (Publish Branch, LSP bracket-path fix, wrapped terminal URLs): version bump, `docs/releases/v0.2.11.md`, status release lines.
- **2026-11-13** — LSP: files under paths with `[ ] ^ |` (e.g. Next.js `[locale]`) now get a language server; their `file://` URI was rejected, leaving Go to Definition / Code Actions disabled.
- **2026-11-13** — Git panel: Push button reads "Publish Branch" for local branches with no upstream and publishes with `git push -u`.
- **2026-11-13** — Java step 0.6: ignored `jdtls_features` test checks 13 everyday editor jobs on the real project (definition across modules, hover, references, symbols, outline, completion, rename ×3, diagnostics, format, organize imports) — all pass; verified / untested list recorded in status. Regression test for jdtls's single spanning rename edit.
- **2026-11-13** — Java step 0.5: a server that exits on its own is detected and marked failed; status-bar Restart button for jdtls, Restart per row in the LSP popover; Clean index… (wipe jdtls's per-workspace index and restart) in the Maven / Gradle menus.
- **2026-11-13** — Java step 0.4: file changes (pom / Gradle / `.java`) are forwarded to jdtls (`didChangeWatchedFiles`), jdtls re-imports automatically (`updateBuildConfiguration: automatic`), and the Maven / Gradle menus get Reload project (`java.project.import`). Verified on the real project via classpath checks.
- **2026-11-13** — Java step 0.3: jdtls import progress (`language/status`) in the status bar (spinner + step, error, hidden when ready) and in the LSP popover row; baseline test replays the real reports through it.
- **2026-11-12** — Java step 0.2: jdtls loads Lombok as a `-javaagent` when the project uses it (jar from the jdtls Install, `~/.m2`, or a one-time download offer) — false "blank final field" errors gone on the real project (4/10 → 0/14 sampled files); launcher script refreshed at launch.
- **2026-11-12** — Java step 0.1: ignored `jdtls_baseline` test measures jdtls on a real Maven project (import time, RSS, Lombok / MapStruct diagnostics, repo pollution); first findings recorded in status.
- **2026-11-12** — Java Services menu: loading spinners while a service starts / stops / restarts, Stop closes the service's terminal, Restart (header + per instance, keeps instance kind and number), service name only (no folder), larger popup (400 × 440).
- **2026-11-12** — Java Services menu: "Allow multiple instances" is a per-service checkbox (further Spring Boot instances take a free port); only the play button starts a service and the menu stays open; running instances group under their service in a folded-by-default accordion (chevron at the far right, play button always first, no padding spacers).
- **2026-11-11** — Fix Start all freezing the editor when launched from a terminal: the `mvn` / `gradle` probe shells now run in their own session (interactive bash sent SIGTTIN to our process group).
- **2026-11-11** — Switching or closing the folder / workspace while a terminal runs a program asks first and stops those programs.
- **2026-11-11** — Services: Start all, Running rows keep the menu open; closing a terminal tab or quitting while a service runs asks first and stops the service.
- **2026-11-11** — Java status bar: Maven and Gradle each get their own menu (Material icons), Services (with Running) its own; long popovers (Java, LSP, JDK) now actually scroll.
- **2026-11-11** — Java Run menu: Running list with detected port + per-service stop and Stop all below it; left-aligned rows; Run File button removed (Services list replaces it).
- **2026-11-11** — File tree: single-folder chains share one row (Java packages dotted below a source root). Java Run menu lists every runnable service up front, run in its own module.
- **2026-11-11** — Java: Run File (Maven exec / Gradle / `java File.java`), Stop for task tabs, saved run configurations, missing-Maven/Gradle check, `JAVA_HOME` for new plain terminals.
- **2026-11-11** — Java Run menu: status-bar Play button lists Maven / Gradle tasks and runs them in a terminal tab with the wrapper (or system tool) and the project JDK as `JAVA_HOME`.
- **2026-11-11** — Java: JDK discovery, per-workspace JDK picker in the status bar, No JDK dialog, jdtls Install (pinned 1.57.0) + launcher that runs on a JDK 21+ and gets the project JDK as default runtime.
- **2026-11-06** — Release prep v0.2.10 (agent chat reopen fix): version bump, `docs/releases/v0.2.10.md`, status release lines.
- **2026-11-06** — Agent chats that fail to reopen (e.g. after a forced quit) stay in the chat list instead of being dropped; `config.json` is written atomically.
- **2026-11-06** — Release prep v0.2.9 (tree Cut / Copy / Paste and multi-select): version
  bump, `docs/releases/v0.2.9.md`, status release lines.
- **2026-11-06** — Tree multi-select: the first Ctrl-click keeps the previously selected row; marked rows get the active fill.
- **2026-11-06** — File tree multi-select: Ctrl/Cmd+click toggles rows; Cut /
  Copy / Paste, Delete and drag-to-move act on all selected rows.
- **2026-11-06** — Tree rows show a Scissors (cut, row dimmed) / Copy icon while on the clipboard.
- **2026-11-06** — File tree Cut / Copy / Paste (context menu + `⌘X`/`⌘C`/`⌘V`
  while the Tree is focused); copies never overwrite (`name copy.ext`).
- **2026-11-04** — Release prep v0.2.8 (Vue, Angular and more languages): version
  bump, `docs/releases/v0.2.8.md`, status release lines.
- **2026-11-04** — ~30 more languages detected (Angular, SCSS/Less, Prisma, Dart,
  Haskell, Terraform, Nix, Elm, …) with server specs and npm Install recipes
  where available; dotfiles like `.bashrc`/`Gemfile` mapped.
- **2026-11-04** — `.vue` files are now a Vue language (HTML highlighting) with a
  `vue-language-server` (`@vue/language-server` + `typescript`) Install recipe, so
  opening one offers the install like other servers.
- **2026-11-04** — Release prep v0.2.7 (one window per folder): version bump,
  `docs/releases/v0.2.7.md`, status release lines.
- **2026-11-04** — Launching `isengard <path>` for a folder/workspace already open
  in a running window raises that window (and opens the file, if one was given)
  instead of starting a second process (`src/instance.rs`).
- **2026-11-03** — Release prep v0.2.6 (agent plans open in the editor):
  version bump, `docs/releases/v0.2.6.md`, status release lines.
- **2026-11-03** — Cursor `create_plan` also opens its plan in the editor; the
  chat card keeps only Build it / Reject.
- **2026-11-03** — Claude plan approval (`ExitPlanMode`) now opens the plan
  markdown in a rendered preview tab (`AgentPanelEvent::OpenPlan`) so it can be
  reviewed before choosing an option.
- **2026-11-02** — Release prep v0.2.5 (SSH agent for git from desktop launch,
  inline `@file` order, Linux notification raise): version bump,
  `docs/releases/v0.2.5.md`, status release lines.
- **2026-11-02** — Git push/pull over SSH now works when launched from the
  desktop: `process::git_command` sets `SSH_AUTH_SOCK` from the user's
  interactive shell (network subcommands only; looked up once on a startup thread; unix only), since GUI launches don't see
  `~/.bashrc` exports (e.g. Proton Pass agent with multiple keys).
- **2026-11-02** — Linux: clicking the agent-finished notification raises the
  window. The notification is posted over D-Bus (`src/notify_linux.rs`, zbus;
  `notify-send` stays as fallback) with a `default` action; on click the
  daemon's `ActivationToken` is handed to the compositor via `xdg_activation_v1`
  on GPUI's own `wl_display` / `wl_surface` (GPUI's `activate_window` has no
  valid token and only made GNOME post an "is ready" notification — two
  clicks). Non-Wayland falls back to `activate_window`; macOS / Windows
  untouched. New Linux deps: `zbus`, `wayland-client`, `wayland-backend`,
  `wayland-protocols`, `raw-window-handle` (all already in the tree via GPUI).
- **2026-11-02** — Agent composer: inline `@file` / folder / image tokens now
  reach the agent at the position they were typed (text, attachment, text, …)
  instead of all attachments being hoisted ahead of the text. Paperclip chips
  and leftover typed `@rel` paths still lead. The user bubble follows the same
  order (text, chip, text, …); paperclip / paste refs trail the text. Inline image refs render as the
  composer's small rounded line-height thumb instead of the 40px attach thumb.
- **2026-10-30** — Release prep v0.2.4 (diff / conflict scroll jitter, stale
  `REBASE_HEAD` banner): version bump, `docs/releases/v0.2.4.md`, status
  release lines.
- **2026-10-30** — Source Control: a leftover `.git/REBASE_HEAD` (git keeps it
  after a rebase that hit a conflict and was continued) no longer shows
  "Rebase in progress" and disables Pull / Push / Discard; only
  `rebase-merge` / `rebase-apply` count, like git itself.
- **2026-10-30** — Fix the shorter pane of the Diff / Conflict view jittering
  (scrolling up and down by itself) while the longer pane is scrolled: the
  panes share one scroll offset but had different scroll extents, so every
  push overshot the shorter pane's end and it painted an over-scrolled frame
  before clamping back. Both panes now get the same extent (shorter one padded
  via `scroll_beyond_last_line`); the mouse-driven sync from v0.2.2 is
  unchanged.
- **2026-10-30** — Release prep v0.2.3 (v0.2.2 CI failed on flaky tests, never
  published): terminal reader task now polls on the scheduler clock under
  `cfg(test)` (cross-thread wakeup panic in `ui_tests`); version bump, notes
  moved to `docs/releases/v0.2.3.md`.
- **2026-10-30** — Release prep v0.2.2 (diff scroll fix, agent subagent-model /
  reject-plan fixes): version bump, `docs/releases/v0.2.2.md`, status release lines.
- **2026-10-30** — Agent: changing the subagent model no longer restarts the
  chat (applies on next agent start); rejecting a Cursor plan now stops the
  turn instead of letting the agent keep running.
- **2026-10-30** — Fix diff view snapping back to the top while scrolling: the
  two panes' scroll sync now only follows the pane under the mouse (else the
  focused one), so a shorter pane's clamped offset is no longer echoed back.
- **2026-10-30** — Source Control refreshes on `.git` state changes (HEAD,
  index, refs, merge / rebase markers) so terminal commits, pulls and rebases
  no longer leave a stale "Rebase in progress"; git calls use
  `--no-optional-locks` to avoid a watcher feedback loop.
- **2026-10-30** — Release prep v0.2.1 (Windows console-window fix, `.git`
  state refresh): version
  bump, `docs/releases/v0.2.1.md`, status release lines.
- **2026-10-30** — Windows: subprocesses (git, Bun, LSP servers, `go`) spawn
  via `process::command` with `CREATE_NO_WINDOW`, so release builds no longer
  flash console windows on Open Folder / LSP install.
- **2026-10-30** — macOS package script: drop `hdiutil -quiet`, retry DMG
  create (v0.2.0 Release CI failed silently after a green universal build).
- **2026-10-30** — README: Claude + Cursor as built-in ACP agents (picker,
  app-local Install, Cursor.app not required).
- **2026-10-30** — Release prep v0.2.0 (Cursor ACP built-in + Source Control
  polish): version bump, `docs/releases/v0.2.0.md`, status release lines.
- **2026-10-30** — Source Control refreshes after every agent turn end (not
  only when worktree files change) so Push(N)/Pull(N) clear after `git push`.
- **2026-10-30** — Source Control repo header: truncate the branch name under
  width pressure, not the repo label.
- **2026-10-30** — Cursor **Build it**: after accept, always queue a continue
  prompt (Cursor stops the plan turn — same-turn execute was a no-op).
- **2026-10-30** — Cursor Plan mode: handle blocking `cursor/create_plan` —
  show the plan card with **Build it** / Reject; Build accepts (nested
  outcome), switches Mode → Agent, and continues the turn.
- **2026-10-29** — Cursor Agent: auto-allow tool permissions (AllowAlways
  preferred) and default launch `--force acp` — Mode does not gate
  approval on ACP, so every tool was prompting.
- **2026-10-29** — Composer Mode/Model/… menus: 240px viewport +
  `overflow_y_scroll` when the catalog is long (wheel was hitting the
  config row’s horizontal scroller instead of the list).
- **2026-10-29** — Cursor model switch: cache Fast/Context/Effort per model so
  the composer does not wait on Cursor’s catalog re-fetch; Utility settings
  also show Context + Fast. Debug/Multitask stay IDE-only — ACP agent only
  advertises Agent/Plan/Ask.
- **2026-10-29** — Cursor ACP: advertise `_meta.parameterizedModelPicker` so
  sessions expose separate Model / Fast / Context / Effort config options
  (same composer chrome as Claude) instead of flat variant strings.
- **2026-10-29** — Source Control Suggest is one `PencilSparkles` menu:
  Generate (heuristic) + Claude + Cursor (compact popover).
- **2026-10-29** — OpusPlan Switch is Claude-only; Cursor keeps the composer
  Model picker (sticky `opusplan` prefs no longer hide it or pin the alias).
- **2026-10-29** — Agent Switch control is the header logo + `ChevronsUpDown`
  (not a separate Bot / ArrowLeftRight buried in the trailing icons).
- **2026-10-29** — Agent choice is per workspace session (`sessions.*.agent`),
  not `config.json` `agent.command`; restart restores the last agent (no
  re-picker).
- **2026-10-29** — Agent panel: empty built-in slot shows Claude | Cursor
  picker (auto-Install on pick); header Material logo + Switch Agent popover
  remounts the other slot; Cursor ACP Phase 2 (Claude ↔ Cursor) done.
- **2026-10-29** — Cursor ACP Phase 1 start: Agent-typed `cursor_login` shows a
  Login button (`cursor-agent login` in the terminal, then `authenticate` on
  reconnect); Claude vs Cursor chat lists are stored in separate session slots.
- **2026-10-29** — Cursor ACP Phase 0: app-local Install of pinned Cursor CLI
  (`…/agents/cursor/`), `agent.command = "cursor-agent"` resolve + panel Install
  copy; recorded `initialize` caps vs Claude (no embeddedContext / resume /
  delete; auth `cursor_login` only).
- **2026-10-29** — Cursor ACP roadmap: Install like Claude (pinned CLI into
  `…/agents/cursor/`, not user PATH / Cursor.app); Phase 0 = app-local smoke.
- **2026-10-29** — `@` mention walk skips `graphify-out/` so generated graph
  files no longer exhaust the walk budget (fixes
  `nested_folder_query_matches_in_this_repo` locally).
- **2026-10-29** — Release prep v0.1.17 (terminal scrollback, OpusPlan
  fix): version bump, `docs/releases/v0.1.17.md`, status release lines.
- **2026-10-29** — Terminal scrollback: mouse wheel / trackpad and
  Shift+PageUp/PageDown scroll history (10,000 lines); selection, links and
  cursor follow the scrolled viewport; typing or pasting snaps to the bottom.
  Apps using the alternate screen or mouse reporting still get the wheel.
- **2026-10-29** — OpusPlan Switch starts off: opening a Claude chat now pins
  the concrete Model (or `opusplan` only if the saved pref says so), so the
  flag setting or a terminal `"model":"opusplan"` no longer turns it on.
- **2026-10-29** — OpusPlan Switch no longer needs terminal `/model opusplan`:
  Claude Code only lists the `opusplan` alias when it is already the
  configured model, so the built-in Claude adapter's new/load/resume/silent
  sessions now carry `_meta.claudeCode.options.settings.model = "opusplan"`
  (flag tier — the user's own model is still what the session reports/runs).
  Also fixes a clippy `?` lint in `preferred_opusplan_id`.
- **2026-10-29** — Release prep v0.1.16 (Open Folder hang fix): version bump,
  `docs/releases/v0.1.16.md`, status release lines.
- **2026-10-29** — Open Folder no longer beachballs on large trees: `FsWatcher`
  returns before any directory walk; macOS/Windows use one recursive watch per
  root (Linux still walks off the UI thread).
- **2026-10-29** — Status roadmap: Cursor (and other) external ACP agents in
  phases 0–5 (smoke via `config.json`, auth, panel switch, capability-gated
  UI, optional `cursor/*` extensions); Claude remains default.
- **2026-10-29** — Docs audit vs codebase: architecture `src/` tree (bun,
  notify, shell_env, workspace/, slash, edits, selection_matches, ui_tests);
  README After-install paths + Bun; design update-dialog sudo + tree Reveal;
  credits download/notify crates; vendor README lists all Kit patches; status
  Windows smoke wording.
- **2026-10-29** — Status: drop stale “Phase 5” framing (Agent panel v1 is
  shipped); lead with current product; gather real gaps (Bun LSP verify,
  Windows notify/smoke, terminal scrollback); Updates line includes Windows.
- **2026-10-29** — README: “Why Isengard” feature blurb (defaults, workspaces,
  Claude Agent, model/utility/Opus Plan, app-local tools, platforms).
- **2026-10-29** — Docs: architecture overview (stack, process map, binary vs
  on-disk, data dirs) at the top of `architecture.md`; README Architecture
  blurb + docs index; credits row for Bun.
- **2026-10-29** — Release prep v0.1.15 (Bun runtime): version bump,
  `docs/releases/v0.1.15.md`, status release lines.
- **2026-10-29** — Bun replaces Node: app-local Bun (pinned 1.4.4) installed from
  a non-dismissable first-run dialog; agent adapter and npm-packaged language
  servers install with `bun add` and run as `bun <script>`; format-on-save and
  Format Document use `bun fmt` for js/ts/json/css/html/yaml/md (project config
  wins), language server for the rest. Indent detection now ignores odd steps.
- **2026-10-29** — Per-file indent detection (tabs / 2 / 4 / 8, else config
  `tab_size`); footer shows `Spaces: N` / `Tab Size: N`; LSP format-on-save and
  Format Document use the tab's indent instead of a hardcoded 4 spaces.
- **2026-10-29** — Release prep v0.1.14 (tool-run cards): version bump,
  `docs/releases/v0.1.14.md`, status release lines.
- **2026-10-29** — Agent chat: 2+ consecutive tool calls (thoughts between them
  included) collapse into one card (`N steps` / live title, collapsed by
  default, auto-open for permission prompts) so long turns stop flooding the
  transcript. Test: `agent_tool_runs_collapse_into_one_card`.
- **2026-10-29** — Added a GitHub bug-report issue template
  (`.github/ISSUE_TEMPLATE/`, blank issues off) and a "Report a bug" section in
  README / CONTRIBUTING, stating issues may not be picked up or fixed.
- **2026-10-29** — Release workflow: `publish` now requires the Linux, macOS and
  Windows jobs to all succeed (it used to publish whenever Linux passed, which
  shipped v0.1.13 without macOS files after the macOS job was cancelled while
  queued, so the macOS updater only offered "Open release page"). A failed job
  is fixed with "Re-run failed jobs".
- **2026-10-28** — Release prep v0.1.13 (macOS notification icon): version
  bump, `docs/releases/v0.1.13.md`, status release lines.
- **2026-10-28** — macOS "Agent finished" notifications now come from Isengard
  itself (`UNUserNotificationCenter` via `objc2-user-notifications`, only when
  running from an app bundle) so they show the app icon; `osascript` (which
  showed Script Editor's icon) remains the fallback for `cargo run`. macOS asks
  to allow notifications on first use. Test: native path is skipped without a
  bundle.
- **2026-10-28** — Renamed `.github/workflows/release-linux.yml` to
  `release.yml` (it builds Linux, macOS and Windows); doc links updated. Use
  `gh workflow run release.yml -f tag=<tag>` for manual runs.
- **2026-10-28** — Release prep v0.1.12 (first Windows release, Rename-chat
  Generate, silent jobs during a turn): version bump, `docs/releases/v0.1.12.md`,
  README / status release lines.
- **2026-10-28** — Improve, Git Suggest and chat-title Generate now work while
  a user turn is running (they run on throwaway sessions): `can_silent_prompt`,
  `can_suggest_commit`, `can_generate_title` and the Improve / history-row Rename
  buttons no longer require an idle chat (Generate that must load an unopened
  chat still does). `apply_update` no longer routes the open chat's stream into
  a running silent job (it would have swallowed the reply and aborted on tool
  calls); `start_silent` keeps a running turn's file tracking. FakeAgent's
  `hold` is now async so it can serve other sessions meanwhile. Test:
  `silent_jobs_run_while_a_user_turn_runs`.
- **2026-10-28** — Rename-chat dialog: Generate no longer closes the dialog and
  renames at once. It shows a spinner, fills the input with the generated title,
  and the chat is only renamed when the user clicks Rename (Cancel aborts the
  silent title turn). New `RenameChatView` + `RenameDialog` state in
  `agent/panel.rs`; UI test `rename_dialog_generate_fills_input_and_saves_only_on_rename`.
- **2026-10-28** — Windows release pipeline without a signing certificate:
  `scripts/package-windows.ps1` (x86_64 zip), `scripts/install-windows.ps1`
  (PowerShell installer, no SmartScreen mark), `windows` job in the release
  workflow, release builds use the GUI subsystem, in-app updater gains
  `InstallKind::WinExe` (rename running exe to `.old`, swap, restart; old file
  cleaned at launch). Tests: `classify_windows`, Windows asset pick, zip swap /
  missing-exe rollback, WinExe update dialog. Not yet run on Windows.
- **2026-10-28** — Release prep v0.1.11 (macOS launch + PATH fixes): version
  bump, `docs/releases/v0.1.11.md`, README / status release lines.
- **2026-10-28** — macOS apps launched from Finder/Dock now adopt the login
  shell's `PATH` (`src/shell_env.rs`), fixing "Claude Agent stopped … env: node:
  No such file" and `oh-my-posh: command not found` in the terminal. The
  login-shell PATH is cached (instant later launches, background refresh) and
  the macOS terminal shell now starts with `-l`. Tests: marker extraction, PATH
  merge, cache round-trip, real login-shell read.
- **2026-10-28** — Fix macOS crash at launch ("Library not loaded:
  liblzma.5.dylib"): CI's Homebrew `xz` was linked dynamically into the arm64
  slice. `xz2` now uses the `static` feature on macOS, and
  `scripts/package-macos.sh` fails if the binary links any non-system library.
  The v0.1.10 release assets were rebuilt from `master` via "Run workflow"
  (the tag itself still points at the pre-fix commit f646dae).
- **2026-10-28** — Release prep v0.1.10 (first macOS release): version bump,
  `docs/releases/v0.1.10.md`, README / status release lines.
- **2026-10-28** — macOS release pipeline without an Apple Developer ID:
  `scripts/package-macos.sh` (universal `Isengard.app`, `.dmg`, `.tar.gz`,
  signed with a self-signed cert or ad-hoc), `scripts/create-macos-cert.sh`,
  `scripts/ci-macos-keychain.sh`, `scripts/install-macos.sh` (curl installer),
  `macos` job in the release workflow (now named Release), README macOS
  install section. In-app updater gains `InstallKind::MacApp` (swap the whole
  bundle after `codesign --verify`, restart). Tests: `classify_macos`,
  macOS asset pick, bundle swap / bad-tarball rollback, MacApp update dialog.
- **2026-10-28** — Agent OpusPlan off now restores the model used before
  turning it on, persisted in `agent_prefs.model_before_opusplan` (survives
  restarts; was in-memory, so it fell back to the first list entry). Tests:
  Mode-picker path, agent Mode/Config updates, Switch click + lock, absent
  alias, restart/stale previous model; Improve cancel now asserts only the
  Improve session is cancelled (FakeAgent records `cancel <sid>`).
- **2026-10-28** — Disabled buttons no longer show the pointer hand: Git
  (Pull/Push/Commit/Discard/Refresh/Open), Search Replace and the chat title
  Generate button now add `cursor_pointer` only when enabled; `outline_btn`
  no longer sets it. Rule + disabled-color convention added to design.md.
- **2026-10-28** — Agent composer: Fast / Opus Plan Switch labels now gray
  with the icons while locked (drawn label, same gray as disabled Mode/Model
  buttons: `muted_foreground` @ 0.5); label
  renamed "Opus Plan".
- **2026-10-28** — Editor right-click on macOS now shows the drawn Kit menu
  instead of the system NSMenu (vendored `gpui-component` `NativeMenu::show`).
- **2026-10-28** — Removed the Open Config File action entirely (it never had
  a shortcut; edit `config.json` by hand). Agent Fast / OpusPlan Switch icons
  now turn gray with the Switch while the agent is running.
- **2026-10-28** — Agent OpusPlan: Mode changes sync model to the Switch —
  on → re-pin `opusplan`, off → re-pin concrete Model (blocks Claude
  `settings.json` `opusplan` bleed); tooltip shows Opus vs Sonnet.
- **2026-10-28** — Agent Improve: while rewriting, the Improve icon becomes ×
  (cancels only the silent session); chat Stop no longer appears for Improve.
- **2026-10-27** — Removed the Edit and View menus, Quit Isengard (still `⌘Q` / `Ctrl+Q`), Open Config File… from the Isengard menu, and
  all File items except Add Folder to Workspace…, Save Workspace As…, Close Folder/Workspace
  (File hidden on welcome). Removed actions keep their keyboard shortcuts.
- **2026-10-27** — Release: bump to 0.1.9 (settings popover outside-click fix, Approve Plan
  keeps Claude's own "No, keep planning" label).
- **2026-10-27** — Agent settings popover closes on outside click again (manual dismiss that
  skips clicks inside its nested model menus).
- **2026-10-27** — Approve Plan: reverted the "Keep planning and View the plan" relabel; Claude's
  own "No, keep planning" label, default reject style, and no plan Preview on click.
- **2026-10-27** — File tree: right-click **Reveal in File Manager** (Finder / File Explorer)
  opens the folder, or selects the file in its folder (`RevealPath`).
- **2026-10-27** — Release: bump to 0.1.8 (terminal Ctrl+C fix, quit protection for terminal
  processes, terminals stopped on quit).
- **2026-10-27** — Terminal: Ctrl+C reaches the shell again (Kit's `Root` bound it to Copy and
  the terminal swallowed it); `Terminal`-context `SendInterrupt` binding wins. Copy is Ctrl+Shift+C.
- **2026-10-27** — Quit: terminals' foreground programs are terminated on quit (SIGTERM,
  SIGKILL after ~1s) so servers don't hold their port; adds `libc` dependency.
- **2026-10-27** — Quit: the running-work prompt also fires when a terminal tab has a
  foreground process (PTY foreground group != shell; Unix only).
- **2026-10-27** — Release: bump to 0.1.7 (in-app package install, agent notifications, quit
  protection, rounded icon).
- **2026-10-27** — Logo: rounded-corner tile (rx 229) in `logo.svg` / `icon-macos.svg`;
  re-exported `icon-1024.png`, `logo-512.png`, `Isengard.ico`, `Isengard.icns`.
- **2026-10-27** — Notifications: use the Isengard logo icon and the Mixkit
  "Long pop" sound (`assets/sounds/agent-done.wav`) instead of the stock icon / clink sound.
- **2026-10-27** — Quit: closing the editor while an agent turn is running asks first
  (Quit Anyway / Keep Working), before the unsaved-files prompts.
- **2026-10-27** — Agent: removed the "What's using your week" per-product section from
  the plan usage detail.
- **2026-10-27** — Agent: when a run finishes (or fails) while Isengard is in the
  background, show an OS notification and play a sound (`src/notify.rs`).
- **2026-10-27** — Updates: the downloaded package/tarball is deleted once the update installs.
- **2026-10-27** — Updates: RPM/DEB installs get an **Install now** button — masked sudo
  password dialog, live package-manager output, then automatic restart.
- **2026-10-26** — Release: bump to 0.1.6 (terminal Tab fix, persisted plan usage bars).
- **2026-10-26** — Terminal: Tab / Shift+Tab now reach the shell (completion works).
  Kit's window `Root` bound them to focus traversal and moved focus out of the
  terminal; `Terminal`-context bindings (`SendTab` / `SendBackTab`) now win.
- **2026-10-26** — Agent: plan usage bars no longer vanish when the usage endpoint
  rate-limits (HTTP 429) — last numbers are saved to disk and shown dimmed, polling
  is 5 min with minutes-long backoff after a 429, and a "rate limited" note shows
  when there is nothing to display.
- **2026-10-26** — Release: bump to 0.1.5 (Check for Updates… fix, chat restore fix).
- **2026-10-26** — Updates: Check for Updates… did nothing (action had no root
  listener); now shows a "Checking…" toast, and update HTTP calls time out.
- **2026-10-26** — Agent: fixed restored chats cutting off the newest replies —
  splicing **N Files** cards added rows the transcript list did not count.
- **2026-10-26** — Release: bump to 0.1.4 (first build with the in-app updater).
- **2026-10-26** — Updates: daily GitHub release check, Isengard > Check for
  Updates…, signed (minisign) + checksummed in-place update for writable
  installs, assisted `sudo dnf|apt|zypper install` for RPM/DEB installs.
- **2026-10-26** — Git panel: each repo is an accordion section (click the header
  to fold to name / count / branch); state persists per workspace session.
- **2026-10-26** — Git: commit message box is disabled while Claude Suggest runs.
- **2026-10-26** — Agent: composer Textarea is disabled while Improve prompt runs.
- **2026-10-26** — Git: Claude Suggest runs in parallel across repos (ACP silent
  jobs keyed by job id; `can_suggest_commit`); one repo's Suggest no longer
  disables the others.
- **2026-10-26** — Release: bump to 0.1.3; CI requires tag == `Cargo.toml`,
  packages use that version, notes from `docs/releases/<tag>.md`.

- **2026-10-26** — Release workflow: fix nfpm download URL
  (`Linux_x86_64` / `Linux_arm64`, not `linux_amd64`).

- **2026-10-26** — CI: harden Add Selection to Agent UI test (call the
  handler; Kit `secondary-l` flaky on Ubuntu runners); ignore hidden
  terminal focus for Ctrl/Cmd+L.

- **2026-10-25** — Linux release packaging: root README, `.desktop` + nfpm
  `.deb`/`.rpm`/tarball (`scripts/package-linux.sh`), GitHub Actions release
  workflow, `docs/releases/v0.1.0.md`.

- **2026-10-25** — File watch: non-recursive per-dir watches that skip
  `node_modules`/build dirs (fixes Linux inotify blowups); status: only
  deferred item is agent switch; live smoke cleared.

- **2026-10-25** — App id `app.isengard.edtir`; file-watch edges (reload
  keeps selection/scroll, delete closes clean / warns dirty, window
  activation reconciles open tabs); more watch skip dirs; status drops
  LSP-bundle / GPL-as-open-TODO.

- **2026-10-25** — Workspace `settings` overlay (font / tab / format-on-save);
  LSP `executeCommand` + `applyEdit` for command-only code actions; drop
  click-verify / Wayland-icon TODOs (verified / ignore).

- **2026-10-25** — Status cleanup: drop Open Recent / terminal-scrollback
  TODOs; cold-start welcome is product design (not a gap); agent switch
  deferred while there’s only one agent.

- **2026-10-25** — Save All: untitled write failure after the Save dialog
  continues the queue (same as on-disk failures); one toast; `after` still
  blocked.

- **2026-10-25** — File Save As… (`⌘⇧S` / `Ctrl+Shift+S`); quit offers Save
  Workspace for untitled multi-root (same as switch); UI tests for Save As,
  dirty-session restore, and the quit workspace prompt.

- **2026-10-25** — UI tests for file-tree create/rename and terminal
  toggle/new-tab; close human “not verified” TODO; agent rule
  `ui-test-coverage` (every UI feature ships a `ui_tests` case).

- **2026-10-25** — LSP: Code Actions, Format Document + format-on-save
  (`lsp.format_on_save`), Rename Symbol (F2), `didSave`, restart servers when
  `lsp` in config changes.

- **2026-10-25** — Agent settings keep dropdown rows; `overlay_closable(false)`
  so nested model menus don’t get eaten; fold ACP `Default (recommended)`
  into inherit.

- **2026-10-25** — Subagent model picker: drop ACP `Default (recommended)`
  so it no longer doubles our empty **Default** (no override).

- **2026-10-25** — Agent subagent progress in chat (ACP `subagents` +
  child-session tool activity); Agent settings **Subagent model**
  (`CLAUDE_CODE_SUBAGENT_MODEL` / `_FORCE`).

- **2026-10-25** — Agent composer `/` slash-command suggestions from ACP
  `available_commands_update` (same picker pattern as `@`).

- **2026-10-25** — Approve Plan “keep planning” → **Keep planning and View
  the plan** (outline, not danger); opens the plan `.md` in Preview.

- **2026-10-25** — Agent permission options stack full-width (one per row),
  including Approve Plan — no side-by-side wrap.

- **2026-10-25** — Session restore: sidebar strip, search query, git
  drafts/selection/box height, dirty/untitled text; terminal layout/cwds
  only (fresh shells, no scrollback).

- **2026-10-25** — Git commit box: pixel height floor (auto 1→6 rows, drag
  to 20) instead of Kit `auto_grow` mid-drag — stops snap-back past the
  auto cap.

- **2026-10-25** — Agent rule: fix `isengard` warnings (do not mute Cargo);
  `.cursor/rules/cargo-warning-free.mdc` + docs; wire `can_prompt` into
  outbound drain so `cargo run` no longer warns `dead_code`.

- **2026-10-25** — Git Claude Suggest scrub strips Co-Authored-By /
  Generated-with / Claude-Session attribution; repo `.claude/settings.json`
  disables Claude Code commit/PR attribution for local + cloud sessions.

- **2026-10-23** — Agent header `SlidersHorizontal` settings: row layout
  `Utility model → Model → Version` (more rows later); global
  `agent.silent_model`; **Chat model** inherits the open chat.

- **2026-10-23** — Git Claude Suggest icon dims at 50% opacity when disabled
  (Material SVG does not pick up Kit’s muted disabled `fg`).

- **2026-10-22** — Silent jobs no longer freeze the open chat: Suggest/title
  keep Send as Send (home prompt can run on the open session); only Improve
  shows Stop; home vs silent turn end paths are split.

- **2026-10-22** — Silent jobs (Improve / title / Suggest) no longer set
  open-chat `turn_running` (throwaway ACP session was already separate;
  the UI was wrongly showing Working… / locking history).

- **2026-10-22** — Git Claude Suggest enables when the Agent panel is Ready
  (`PromptabilityChanged`); disabled (no click / no toast) otherwise.

- **2026-10-22** — Git commit Suggest is two icon buttons: heuristic
  (`WandSparkles`) and Claude (Material `claude` icon); AI no longer falls
  back to the heuristic.

- **2026-10-22** — Silent agent jobs (Improve, chat title, Git Suggest) run
  on a throwaway ACP session so the open chat’s context is not polluted.

- **2026-10-22** — Agent Improve icon is `PencilSparkles` (was `Sparkles`,
  same as Claude Auto mode); opted into `ExtraIcons` so it actually loads.

- **2026-10-22** — TSX syntax highlighting: re-register Kit's `tsx` grammar
  with TypeScript highlights + JSX captures (`assets/highlights/tsx_jsx.scm`);
  Kit had only the short `HIGHLIGHTS_QUERY` delta so `.tsx` looked plain.

- **2026-10-22** — Agent Improve keeps inline `@` mention chips (and
  paperclip attachments) when rewriting the draft; only plain text is
  replaced.

- **2026-10-22** — Plan usage accordion expands to full content height (no
  inner scroll); transcript keeps the remaining `flex_1` space.

- **2026-10-22** — Plan usage fetch refreshes the Claude OAuth access token
  (and persists the rotated refresh token) before calling `/oauth/usage`, so
  expired tokens no longer hide the bars until restart.

- **2026-10-22** — Plan usage accordion under the Agent header (chevron +
  5h/Week; expand capped at 240px so transcript height is preserved). Fetch
  backs off 5→60s on OAuth 429 when no bars yet.

- **2026-10-22** — Agent header shows session title only while busy (no
  activity suffix / Spinner); turn activity stays in the transcript footer.

- **2026-10-22** — Agent chats auto-title after the first turn (silent ACP
  turn; Claude sends no `session_info_update`); rename / Generate unchanged.

- **2026-10-22** — Agent toggle is `Ctrl+Shift+B` / `⌘⇧B` (dropped Ctrl+Alt);
  status-bar Sidebar / Terminal / Agent tooltips show the shortcut.

- **2026-10-22** — Agent interactive QA: FakeAgent UI tests for permission
  answer, chat delete, and Install/Login screens; live Claude smoke checklist
  in status.

- **2026-10-22** — Chat/Markdown code blocks: Ayu Darker tokens on muted gray
  background; Linux NativeMenu fallback no longer steals editor focus (selection
  highlight stays on right-click → Add Selection to Agent).

- **2026-10-22** — Terminal selection → Agent: `⌘L` / `Ctrl+L` and right-click
  Add Selection to Agent attach a `Terminal` snippet chip (same path as
  editor selection).

- **2026-10-22** — Agent transcript keeps ~half-pane empty scroll space below
  the latest message (Kit `MessageScroller::with_bottom_space`) so long chats
  are not glued to the composer.

- **2026-10-22** — Agent composer ghost **Improve** (`Sparkles`) left of Send:
  silent ACP rewrite into the draft for review; never auto-sends.

- **2026-10-22** — Plan usage bar tooltips show reset time in local date/time
  (e.g. `Thu Oct 22, 2026 3:10 PM`) instead of raw UTC ISO-8601.

- **2026-10-22** — Claude plan usage expand overlays the transcript instead of
  pushing chat down (absolute under the slim 5h/Week strip).

- **2026-10-22** — Claude plan usage bars no longer vanish when the OAuth
  usage endpoint returns HTTP 200 with null `five_hour` / `seven_day`
  (merge keeps the last good windows).

- **2026-10-22** — Editor right-click → Add Selection to Agent (same as
  `⌘L` / `Ctrl+L`); Kit `Editor::context_menu` now receives the default
  menu so apps can append without rebuilding Cut/Copy/Paste.

- **2026-10-22** — File tree drag: dropping on an invalid target (e.g. itself)
  clears the hover and can no longer fall through and move the item to the root.

- **2026-10-22** — File tree: folders toggle on click instead of mouse-down,
  so dragging a folder no longer expands it.

- **2026-10-22** — Multi-root workspaces: drag a root folder in the tree to
  reorder; the first root is the agent's primary folder, so moving a root to
  the top reconnects the agent there.

- **2026-10-22** — File tree: drag files/folders onto a folder (or blank
  space → root) to move them; open tabs are remapped.

- **2026-10-22** — `⌘L` / `Ctrl+L` (Edit > Add Selection to Agent) attaches
  the editor selection — or the whole file if nothing is selected — as a
  prompt chip and shows the Agent panel.

- **2026-10-22** — Agent prompt accepts drag-drop attach from the file tree,
  an editor tab, or the OS file explorer (chips; same path as Paperclip).

- **2026-10-22** — Agent `@` mentions are Kit inline tokens **inside** the
  prompt Textarea (folder/file icon + basename, or image thumb); paperclip
  chip row stays Attach / paste / drag-drop.

- **2026-10-22** — Agent **N Files** pins above the composer as a full-width
  layout strip (`border_t`, edge-to-edge — not an inset card); still drops
  paths on Source Control discard.

- **2026-10-22** — Agent **N Files** cards persist on `AgentChat.file_changes`
  and are spliced back after `session/load`; restore retries as history
  `Update`s arrive so a full editor restart no longer loses them (in-session
  close/reopen already kept the panel in memory).

- **2026-10-22** — Claude plan usage bars: normal band uses
  `muted_foreground` instead of green; yellow (≥70%) and red (≥90%) unchanged.

- **2026-10-22** — Gate `Command` import in `agent/limits.rs` to macOS so
  Linux `cargo run` is warning-free.

- **2026-10-22** — Modal dialogs: no enter animation / panel shadow, and the
  host is clipped to the Linux CSD content frame so the dim overlay no longer
  paints into the transparent window-shadow padding (looked like a slab under
  the chrome). Toasts keep motion.

- **2026-10-21** — Agent panel shows Claude plan usage (5-hour session +
  weekly) as two green/yellow/red bars under the header, polled every 2 min
  from Anthropic's OAuth usage endpoint with the existing Claude Code login.

- **2026-10-21** — Agent composer Mode / Model / Version / Context / Fast /
  Effort picks persist across restarts and new chats: saved per
  folder/workspace (`sessions.<key>.agent_prefs`) plus a global last-used
  fallback, re-applied on every session open (unknown values skipped).

- **2026-10-22** — Fix every `cargo clippy --all-targets` warning (let-chains,
  `clamp`, `contains`, type alias for diff ranges, `allow`s on the few
  wide-signature render helpers) so clippy is warning-free again.

- **2026-10-22** — Agent login reconnects by itself when the login terminal
  program exits (`add_command_session` takes an exit hook); Retry stays as a
  fallback. Roadmap drops auto-retry and "Import from Claude Code…".

- **2026-10-22** — File watching (`notify`): outside edits reload clean tabs,
  re-list loaded tree folders without losing expand state, and refresh Source
  Control; dirty tabs keep their edits and warn once.

- **2026-10-21** — Agent transcript tightens space between consecutive tool
  rows (shell execute…): scroller `pb_2`, tool/file-change entry padding
  reduced (was section-sized `pb_8` gaps).
- **2026-10-21** — Explorer tints dirty git paths (and parent folders):
  modified warning, new/untracked success, delete/conflict danger.
- **2026-10-21** — Agent **N Files** card starts collapsed; Review button
  removed (expand + row click to open).
- **2026-10-21** — Source Control auto-refreshes when the agent writes,
  finishes Edit/Delete tools, or ends a turn with shell file changes.
- **2026-10-21** — Agent **N Files** card also diffs the git worktree since
  turn start (shell `echo`/`rm`/…), not only Write/Edit tool RPCs.
- **2026-10-21** — Agent **N Files** summary also tracks Edit/Move tool
  completions (Claude often skips `fs/write_text_file` and only sends the
  tool row) — card appears under the turn’s reply.
- **2026-10-21** — Agent transcript shows an end-of-turn **N Files**
  summary (line `+/-`) for writes/deletes.
- **2026-10-21** — Status-bar toggles (sidebar, terminal, agent) show an
  info-blue icon when active instead of the gray `selected` background.
- **2026-10-21** — Agent Mode/Model band is a fixed 36px row (scroll, no
  wrap); open no longer clears options with `None` — stops the composer
  height jump when controls arrive.
- **2026-10-21** — `⌘N` / `Ctrl+N` in the Agent composer starts a new chat
  (not New File); File menu / editor focus keep New File.
- **2026-10-21** — Context used/size shows on session open/switch as
  `— / {window}` until the agent’s first `usage_update`.
- **2026-10-21** — Model picker uses `Cpu` (not `Bot`); Mode list hides
  Claude Auto when the selected model is older than 4.6.
- **2026-10-21** — Agent header / chat list show context used/size from
  ACP `usage_update`; advertise compaction so agents can notify when they
  auto-compact near the window limit.
- **2026-10-21** — Queued follow-ups show under the composer with
  per-item remove (`CircleX`).
- **2026-10-21** — Rename → Generate titles any chat (cache or load);
  Mode tap icon follows Ask / Auto / Plan / accept-edits.
- **2026-10-21** — Follow-ups while the agent is busy are queued (FIFO);
  Send stays as Queue beside Stop; drained when the turn ends.
- **2026-10-21** — Composer config taps show Lucide icons (Shield/Bot/Tag/
  Maximize2/Zap/…) so Mode vs Model vs Context vs agent are not label-only.
- **2026-10-21** — Composer config pickers move to their own wrapping row
  above Attach/Send so Mode/Model/Context/Fast no longer overflow.
- **2026-10-21** — Composer Fast is a Switch labeled Fast; Context picker
  when the model list has 200K/1M (etc.) variants for the selection.
- **2026-10-21** — Model picker splits family + version (Sonnet / 4.5);
  Fast mode shows as On/Off (was mislabeled Version).
- **2026-10-21** — New Chat uses `Plus`; rename dialog can AI-Generate a
  title from the open transcript (silent ACP turn).
- **2026-10-21** — Agent header shows session title; Mode / Model pickers
  sit on the composer row.
- **2026-10-21** — Agent chat rename (history Pencil) + ACP mode/model
  pickers when the session advertises them.
- **2026-10-21** — Git Suggest uses the Ready ACP agent for a commit-message
  draft (any agent; silent turn); falls back to the path heuristic when
  none is connected.
- **2026-10-21** — User chat bubbles are selectable (`TextView`), matching
  agent replies.
- **2026-10-21** — Agent attachment chips drop the leading `@` (basename /
  image thumb only); chat refs use Material icons, not Lucide.
- **2026-10-21** — Agent `@` / attachment chips use Material file icons
  (same as the tree); turn activity Spinner also shows at the bottom of
  the chat transcript.
- **2026-10-21** — `@` fuzzy search gives each workspace root its own walk
  budget so a huge primary folder cannot hide files in secondary roots.
- **2026-10-21** — Agent image attach re-encodes ICO/BMP/TIFF to PNG so
  Claude can read favicons and similar (UI thumb still uses the original).
- **2026-10-21** — `@` can attach multi-root workspace folders themselves
  (`@royal5g-system`); Harness UI test opens a two-root mock workspace.
- **2026-10-21** — `@` mention walk is plain FS (not gitignore) so nested
  folders always match; Harness UI test covers empty `@` + filter on a
  mock nested workspace.
- **2026-10-21** — Empty `@` lists nested workspace folders (not only
  top-level); browse-into-folder requires a trailing `/` (→/Tab).
- **2026-10-21** — Attachment remove (`CircleX`) sits on the top-right
  corner of each chip/thumb.
- **2026-10-21** — Attachment chips bottom-align with image thumbs; `@`
  click attaches folders again (→/Tab still dives).
- **2026-10-21** — Paperclip picks files only (no accidental `@Pictures/`
  folder); composer stays mounted while the session opens so chat history
  does not jump when Send appears.
- **2026-10-21** — Agent image attaches (disk / paste / multi-select) show
  40px thumbnails in the composer and user bubble (no longer file/folder
  chips); each selected image is its own preview.
- **2026-10-21** — `@` mention ↑↓ scrolls the selected row into view.
- **2026-10-21** — `@` root listing no longer clipped to 8 rows (fuzzy
  search still capped; build dirs still skipped).
- **2026-10-21** — Agent Stop uses a solid square (Lucide `Square` is hollow).
- **2026-10-21** — Agent Stop is `.danger()`; mentioned files/folders show
  as icon + name chips in the user bubble.
- **2026-10-21** — Agent Paperclip opens the OS file/folder picker
  (replaced active-file / selection attach buttons).
- **2026-10-21** — Slimmer `@` mention menu; Enter attaches folders too
  (→/Tab still dives in).
- **2026-10-21** — Agent composer `@` mention menu: workspace file/folder
  list (filter, dive into folders, Enter attaches).
- **2026-10-21** — Fix agent file attach: tree selection when no text tab;
  embed file text as `<context>` when the agent lacks `embeddedContext`;
  attach events no longer gated on panel Entity eq.
- **2026-10-21** — Agent composer attachments: active file / selection
  chips, paste image or paths; ACP `resource` / `resource_link` / `image`
  from agent prompt capabilities (`agent::prompt`, `base64`).
- **2026-10-21** — Dropped unused ACP client `terminal/*` (Claude Agent
  0.94.0 never calls it). Kept agent header live activity text (tool title /
  Thinking…).
- **2026-10-21** — Agent sees every root of a multi-root workspace (other
  roots sent as ACP `additionalDirectories`; folder add/remove reconnects).
- **2026-10-21** — Agent chats per folder/workspace: one panel per
  workspace with its own chat index in `sessions` (Isengard-started chats
  only), header chat list (open / delete), background turns finish after a
  switch then the agent stops, return resumes without replay, restart
  reloads via `session/load`. `acp::testing::FakeAgent` for tests;
  `notify_warning` toast.
- **2026-10-21** — Agent panel v1 (replaces the planned direct-API Claude
  panel): right-hand chat with external agents over the Agent Client
  Protocol (`agent-client-protocol` 3.4.0, own thread, no Tokio). Built-in
  Claude Agent (`@agentclientprotocol/claude-agent-acp` 0.94.0) installs
  app-locally and uses the Claude Code login; custom agents via
  `config.agent`. Streaming replies, tool rows, plan, inline permissions,
  Stop / New Chat, buffer-aware file read/write, terminal login. Dropped the
  unused `AppConfig.model`; `npm_install` shared with LSP installs; terminal
  can run one-off command tabs.
- **2026-10-20** — Tree path actions (`RenamePath`, `DeletePath`, `NewFileIn`,
  `NewFolderIn`, `RemoveWorkspaceFolder`) moved from `app/actions.rs` to
  `ui/file_tree.rs`; `ui/` no longer imports `app`. No behavior change.
- **2026-10-20** — Headless UI integration tests (`src/app/ui_tests.rs`) for
  dirty mark/undo, Save, Save All failure and tab-close dialog; config path is
  disabled under test; LSP event pump uses `recv_async` (blocking recv hung the
  test scheduler).
- **2026-10-20** — Dirty mark is derived from a saved-text rope snapshot, so
  undoing back to the saved text clears it; Save All no longer stops at the
  first failed file (one toast lists all failures; close/quit/switch still
  cancelled).
- **2026-10-20** — Moved welcome screen `src/ui/welcome.rs` → `src/app/welcome.rs`
  (it renders from `IsengardApp`); removes the `app` ↔ `ui::welcome` import
  cycle. No behavior change.
- **2026-10-20** — Agent tooling: optional local graphify code graph of `src/`
  (gitignored; scope in `.graphifyignore`, `docs/` excluded and read directly);
  graphify rules added to both `CLAUDE.md` and `AGENTS.md`.
- **2026-10-18** — Split monolith `app.rs` (~6k) into `src/app/` by concern
  (actions, tabs, workspace/session, files/tree, lsp, search, git, terminal,
  chrome, render); docs map updated. No behavior change.
- **2026-10-18** — LSP catalog: Install returns after Remove — `installed` means
  app-local (or live), not PATH; ready-cache pinned false while uninstall runs.
- **2026-10-18** — LSP status marks are block-style squares (status-bar badge +
  catalog rows), not Kit’s round `Badge::dot` / `rounded_full`.
- **2026-10-17** — LSP Install/Remove: dismiss the catalog popover and restore
  editor focus so File > Close Folder/Workspace keeps a live menu target.
- **2026-10-17** — LSP catalog: cache `is_server_ready` (PATH / rust-analyzer
  `--version`) so a missing server no longer stalls scroll and UI animation on
  every status-bar paint; skip re-spawn while start is in Error until retry.
- **2026-10-16** — Selection matches / scroll: ignore editor observe no-ops
  (scroll + blink) — only refresh matches when the selected range changes and
  only re-render the app when Ln/Col changes.
- **2026-10-16** — Selection matches: stop materializing the whole buffer on
  every cursor move (`value()`); clear immediately when idle, debounce scans
  (~50ms), skip files >512 KiB.
- **2026-10-16** — Drag to reorder editor tabs and terminal tabs within each
  strip (left `drag_border` insert; trailing drop zone; session order persists).
  Editor drag binds on `Tab` (not a parent wrapper) + unique `element_id`
  (Kit defaulted every standalone tab to id 0).
- **2026-10-16** — Stuck managed tooltips: Kit hide + deferred re-hide on
  click; also `dismiss_tooltip` on workspace switch, tab/terminal close,
  welcome recent open/remove, and conflict Accept (trigger unmount paths).
- **2026-10-14** — LSP Install downloads into `…/isengard/lsp/` (app-local
  first, PATH fallback); Remove deletes that tree only (no OS package cmds).
- **2026-10-16** — Selection matches: soft-highlight other exact occurrences
  of the selected text. Skip no-op `set`s (Kit always notifies). Fill uses
  Kit's hover wash (`selection` with `s: 0.1`) so matches match symbol hover.
- **2026-10-16** — Completion docs popover: content-sized list+docs (not
  stretched to full remaining width), sidebar-aware clamp, stack when tight,
  docs scroll at 240px max height (vendored Kit patch on `gpui-component`).
- **2026-10-16** — Auto-import completions: advertise `resolveSupport` /
  `labelDetailsSupport`, enable tsserver module-export prefs, resolve items
  for `additionalTextEdits`, show import source in `detail`, and apply
  import edits on Tab/Enter accept (restart the language server once).
- **2026-10-16** — Completion accept: synthesize/clamp `textEdit` to the
  typed segment after `.` so Enter keeps `a.map` (Kit's latch otherwise
  replaces the whole `a.map` with `map`). Tab accepts the open menu
  (Kit only bound Tab → indent).
- **2026-10-16** — Rank/filter completions by the segment after `.` (Kit
  latches `a.map` as the query; without this, `flatMap` outranks / hides `map`).
  Drop superseded completion replies so a slow `a.` response cannot overwrite
  the refined `a.map` menu.
- **2026-10-16** — Fix stale/wrong completions: sync `didChange` on the
  request path before completion (Kit raced ahead of the Change subscription),
  and treat queries ending in `.` as TriggerCharacter.
- **2026-10-16** — Fix completion popup empty: normalize Kit's bogus
  multi-char `triggerCharacter` to LSP `Invoked` before the server sees it.
- **2026-10-16** — Fix go-to-definition crash: defer cross-file open so we
  don't nest GPUI entity updates inside the editor.
- **2026-10-14** — LSP row status is a fixed circular dot (not a collapsed bar).
- **2026-10-14** — LSP popover lists only active-language + installed servers
  (not the full registry dump).
- **2026-10-14** — LSP status icon opens a catalog with Install / Remove icon
  actions (registry recipes; not bundled servers).
- **2026-10-14** — Opt in `BrainCircuit` / `Circle` Lucide assets so the LSP
  status-bar icon actually paints.
- **2026-10-14** — Status bar LSP is one icon; click opens server list to
  Remove (uninstall), with a status badge on the icon.
- **2026-10-14** — Toast messages wrap instead of clipping (long LSP install
  errors).
- **2026-10-14** — Missing language server offers an Install dialog (known
  recipes run rustup/npm/pip/…); otherwise a toast.
- **2026-10-14** — LSP registry covers common PATH servers; `config.json`
  `lsp` overrides + Isengard → Open Config File… (no bundled servers).
- **2026-10-14** — LSP IntelliSense MVP: stdio client + Kit providers
  (completion, hover, go-to-definition, diagnostics).
- **2026-10-14** — Diff/conflict preview tabs restore across sessions
  (while the path is still dirty).
- **2026-10-14** — Active diff/conflict tab highlights its Source Control
  change row.
- **2026-10-14** — Diff/conflict tabs open scrolled to the first change.
- **2026-10-14** — Conflict Accept chips align with the text column
  (folding off; Kit gutter + pad inset).
- **2026-10-12** — Conflict Accept chips sit at column 0 of each hunk
  (line numbers off on conflict panes).
- **2026-10-10** — Conflict Accept chips sit on each hunk line (not the
  toolbar); whole-file Accept unchanged.
- **2026-10-09** — Diff/conflict side-by-side panes lock scroll together.
- **2026-10-09** — Diff/conflict overview ticks fill the full scrollbar
  track width (no inset).
- **2026-10-09** — Diff/conflict overview marks pin top+bottom (no
  full-height stretch); track width = Kit scrollbar; merge banner turns
  warning yellow when conflicts are cleared.
- **2026-10-09** — Conflict Accept only in editor toolbar; Edit/Preview
  `ButtonGroup` uses `.small()` to match; demo uses a long conflict file.
- **2026-10-09** — Conflict open: Current | Incoming side-by-side tab
  (diff highlights + Accept toolbar).
- **2026-10-09** — Conflict rows: Accept Current / Incoming (whole
  file); Commit refuses paths that still contain conflict markers.
- **2026-10-09** — Source Control surfaces merge/rebase/cherry-pick
  conflicts (banner + `U` rows first; open file not diff; lock
  Pull/Push/Discard; seed `MERGE_MSG`) — no line/block resolver.
- **2026-10-08** — Panel header rows share `PANEL_HEADER_ROW_H` (36px):
  sidebar chrome, explorer/git toolbars, editor tabs (`Tab::large`), Edit/
  Preview bar — bands align across the split.
- **2026-10-08** — Close Folder/Workspace: stable app focus after Git tab,
  WeakEntity menu fallback, defer close past AppMenuBar dismiss (Git chrome
  focus was ephemeral and dropped the action).
- **2026-10-08** — Explorer tree toolbar: folder/workspace name left,
  New File / New Folder right (`justify_between`).
- **2026-10-08** — Font size menu items only when an editor tab is open
  (hidden on empty welcome).
- **2026-10-08** — Title-bar menus omit dead actions by state (welcome /
  folder / tabs); Close Folder vs Close Workspace; toast on dialog/PTY/
  save-cancel failures that previously failed silently.
- **2026-10-08** — Git Push toast uses git’s own success text (e.g.
  `Everything up-to-date` from stderr), not a synthetic "Pushed".
- **2026-10-08** — Git busy: disable sibling actions; spinner only on the
  button that started Pull/Push/Commit/discard.
- **2026-10-08** — Git label-only busy buttons (Pull/Push/Suggest/Commit)
  set a `Loader` icon so Kit `.loading()` actually paints a spinner.
- **2026-10-08** — In-flight Button `.loading()` rule in design.md; git +
  search replace use spinners; git checkboxes get `cursor_pointer`.
- **2026-10-08** — Git commit selection defaults to none selected.
- **2026-10-08** — Git commit selection: per-file + select-all checkboxes;
  Suggest/Commit use selection only (`git add -- paths`).
- **2026-10-08** — Git Pull/Push labels show behind/ahead counts vs
  upstream (`Pull (N)` / `Push (N)`).
- **2026-10-08** — Git Commit disabled while the message is empty/whitespace.
- **2026-10-08** — Git repo sections: bottom border only between repos
  (not under a single or last section).
- **2026-10-08** — Git panel Suggest fills commit box from change paths
  (Add/Update/Remove + optional docs:/test:; no AI, does not commit).
- **2026-10-08** — Git change rows: Open File icon (permanent tab, like
  the tree) next to discard.
- **2026-10-08** — Git diff overview ruler: absolute overlay (flex sibling
  blew out pane height); ticks still via document fractions.
- **2026-10-08** — Git side-by-side diff: overview-ruler ticks on each
  pane (Kit scrollbar has no marker API).
- **2026-10-08** — Git side-by-side diff: line highlights (delete/insert
  fills) via `similar`.
- **2026-10-08** — Git change preview: equal side-by-side HEAD | Working
  Tree panes, both read-only (replaces unified diff tab).
- **2026-10-08** — Git sections: flush layout, bottom border only (no cards).
- **2026-10-08** — Git changes: Material icons, status letter on the right,
  discard file / discard all (confirm); Refresh ghost icon-only.
- **2026-10-08** — Git panel UX: strip order Explorer|Git|Search; commit
  textarea; outlined buttons; bordered repo sections; collapsible changes;
  click opens read-only diff preview.
- **2026-10-08** — Minimal Source Control sidebar (stacked multi-root repos;
  status / commit-all / pull ff-only / push via CLI `git`).
- **2026-10-08** — Remember main window size/position/maximized in
  `config.json` across launches.
- **2026-10-08** — Project search speed: parallel walk, cancel on new query,
  skip build/media dirs & >1 MiB files, aho-corasick prefilter, paint ≤500 hits.
- **2026-10-08** — Project search: highlight match in result rows and in the
  editor on preview click (`RangeDecoration` fill + selection).
- **2026-10-08** — Project search file headers use Material `tree_icon`
  (same as tree/tabs).
- **2026-10-08** — Explorer / Search toggle back at the top of the sidebar
  (status bar only shows/hides the panel).
- **2026-10-08** — Sidebar icon buttons use `.small()` (was `.xsmall`);
  search find/replace rows use `gap_3`; status line only when non-empty.
- **2026-10-08** — Embed Lucide `FolderTree` / `Search` (+ search option icons).
- **2026-10-08** — Project Find & Replace in the left sidebar (Explorer ↔
  Search); `⌘⇧F` / Edit > Find in Files; replace-all confirm; `.gitignore`
  + open-buffer aware (`src/search`).
- **2026-10-08** — Toast icon/text vertically centred via custom notification
  content (`notify_success` / `notify_error`); tab/recent × stay `.ghost()`.
- **2026-10-08** — Kit semantic variants: discard dialog buttons
  `.danger().outline()`; success/error toasts typed (design §3).
- **2026-10-08** — Embed Lucide `FilePlus` / `FolderPlus` via `AppAssets`
  (default Kit icons + those two); tree toolbar uses them.
- **2026-10-08** — File tree toolbar icons: `FilePlus` / `FolderPlus`.
- **2026-10-08** — File tree mini toolbar: New File / New Folder (for when
  the tree has no blank space to right-click).
- **2026-10-08** — Right-click empty space in the file tree → New File /
  New Folder at the workspace root.
- **2026-10-08** — New File / New Folder are inline in the tree (same as
  rename); no name modal.
- **2026-10-08** — Removed Delete Permanent; tree Delete is Trash-only.
- **2026-10-08** — Tree click keeps Tree focus (preview open no longer steals
  it); Delete / F2 work after selecting a file.
- **2026-10-08** — File tree Delete → OS Trash.
- **2026-10-08** — File tree rename is inline in the row (no modal); New
  File/Folder still use a name dialog.
- **2026-10-08** — File tree: context menu New File/Folder (dirs), Rename /
  Delete; `F2` / `Delete`/`Backspace` on tree selection.
- **2026-10-08** — Terminal selection: `write_to_primary` only on
  linux/freebsd so macOS/`cargo run` compiles again.
- **2026-10-07** — New File in workspace stays in-memory until Save; Linux
  title-bar close runs unsaved-changes quit dialog.
- **2026-10-07** — Save / Save All no longer show a toast on success.
- **2026-10-07** — New File: welcome opens untitled buffer (save on demand);
  with a folder/workspace, auto-creates under active tree dir / root.
- **2026-10-07** — Terminal copy shows a "Copied" toast; URL hover underline
  sits farther under the glyphs (`font_size` + 5px).
- **2026-10-07** — Terminal paste: `TogglePreview` no longer steals
  `Ctrl+Shift+V` / `⌘⇧V` while Terminal focused; URL hover underline is one
  continuous stroke with a gap below the glyphs.
- **2026-10-07** — Terminal copy/paste use OS chords (Linux/Win
  Ctrl+Shift+C/V; macOS ⌘C/V); URL hover underline + pointer cursor.
- **2026-10-07** — Terminal: mouse selection (word/line clicks), copy/paste,
  Ctrl/Cmd+click to open URLs.
- **2026-10-07** — Notifications clear the status bar (`margins.bottom` =
  status-bar height + 16px).
- **2026-10-07** — Reverted no-animation experiment; Kit dialog/toast motion
  is default again (`reduce_motion` left off).
- **2026-10-07** — Cross-platform Development setup in architecture (macOS /
  Linux / Windows) + app-icon matrix; `scripts/install-dev-icon.sh` /
  `.ps1` entrypoints (Windows `.exe` icon already via `build.rs`).
- **2026-10-07** — Linux app icon for `cargo run`: `WindowOptions::{app_id,icon}`
  (X11) + `scripts/install-linux-dev-icon.sh` for Wayland panel matching.
- **2026-10-07** — Editor tab file icons: `tree_icon` + name as `Tab`
  children (`gap_2`, match file tree); avoid `Tab::prefix` (extra gap).
- **2026-10-07** — Sidebar width/visibility and terminal height persist per
  workspace/folder session (not globally).
- **2026-10-07** — Terminal tabs (cwds + visibility) persist in the workspace
  session and restore when reopening the editor.
- **2026-10-07** — Multi-tab terminals; root picker only when creating a
  session (New Terminal / first open), not when un-minimizing.
- **2026-10-07** — Multi-root terminal folder dialog: ↑↓ / Enter / Escape.
- **2026-10-07** — Terminal only while a folder/workspace is open (not on
  welcome).
- **2026-10-07** — Multi-root: opening the terminal asks which folder to use
  as the shell cwd.
- **2026-10-07** — Terminal open/closed state persisted in config
  (`terminal_visible`).
- **2026-10-07** — Panel chrome: status-bar Show/Minimize Terminal + Toggle
  Sidebar; terminal/sidebar sizes persisted in config across hide/show.
- **2026-10-07** — Terminal panel sits under the editor column only (file tree
  keeps full height).
- **2026-10-07** — Bottom integrated terminal: `v_resizable` panel, default
  shell via `portable-pty` + adapted `alacritty_terminal` view; View >
  Toggle Terminal / `Ctrl+\``.
- **2026-10-07** — Welcome Start: two columns (workspace | folder/file) with
  a vertical separator; unique icons per action.
- **2026-10-07** — Welcome Start: side-by-side rows + unique icons
  (LayoutDashboard / FolderClosed / FolderOpen / File / FileText).
- **2026-10-07** — Welcome + File menu Start grouping: Open/New Workspace,
  separator, then Open Folder / Open File / New File (`⌘N` / `Ctrl+N`).
- **2026-10-07** — Welcome + File menu: New Workspace… (pick folders, save
  `.isengard-workspace`) and New File… (`⌘N` / `Ctrl+N`; creates empty file).
- **2026-10-07** — Added [credits.md](credits.md): recognition for GPUI Kit,
  Zed/GPUI, Lucide, Tree-sitter, Ayu Darker / Ayu, fonts, Material Icon Theme,
  and direct crates.
- **2026-10-07** — Docs restructure: living hand-off under `docs/` (status,
  architecture, design) + single `changelog.md`; root `AGENTS.md` /
  `CLAUDE.md` are stubs. Removed duplicate DESIGN/CLAUDE changelogs.
- **2026-10-07** — Tab right-click: Close / Close Others / Close All (Kit
  `Tab`s in `h_flex` + `ContextMenu`; `TabBar` cannot host menus).
- **2026-10-07** — Slogan "The already configured editor" on welcome, About,
  and cargo-bundle short_description.
- **2026-10-07** — Session restore also keeps per-tab cursor (line/col) and
  editor scroll offset.
- **2026-10-07** — Session restore: multi-root expand respects collapsed roots
  (`expand_paths` applies the saved set; nested expands under a collapsed
  parent are not persisted).
- **2026-10-07** — Session restore: open tabs + expanded tree dirs persisted
  per folder/workspace in `config.json` (`sessions`); restored when reopening
  from welcome / Open / CLI. No dirty-buffer or cold-start auto-open.
- **2026-10-07** — File tree hover full-bleed (no tree `px`; inset on row content).
- **2026-10-07** — Dropped the file-tree header label (name lives in the title bar).
- **2026-10-07** — Indent guides: paint every ancestor column through all
  descendants (incl. last child) + 1px overlap; multi-root skips only the
  cross-root rail.
- **2026-10-07** — Dropped unused `document::is_svg` (SVG via `Language::Svg`).
- **2026-10-07** — File tree: depth-0 rows align with the workspace title
  (`px_3`); each nest is one `INDENT_COL` only (no extra `INDENT_BASE`).
  Multi-root still suppresses only the cross-root rail.
- **2026-10-07** — SVG Edit/Preview like Markdown (buffer → `Image::from_bytes`);
  View menu "Toggle Preview" covers both. Raster images remain image-only.
- **2026-10-07** — Image preview tabs (`img(path)` for png/jpg/gif/webp/…).
- **2026-10-07** — Notifications bottom-right (`theme.notification.placement`).
- **2026-10-07** — Markdown Edit/Preview toggle via Kit `TextView::markdown`
  (toolbar + View menu + `⌘⇧V` / `Ctrl+Shift+V`). Not the same as preview tabs.
- **2026-10-07** — Unsaved tab indicator: blue square (`theme.blue`; was yellow).
- **2026-10-07** — Close/remove × use Kit ghost default (removed red-hover
  `destructive_icon_button` / dialog override).
- **2026-10-07** — Modal dialogs centred in the window (`center_dialog`; Kit
  default was top ~10%). Context menus unchanged.
- **2026-10-07** — Unsaved tabs: yellow square indicator (`theme.yellow`).
- **2026-10-07** — Preview tabs (VS Code-style): tree single-click = preview,
  double-click file/tab or edit = pin.
- **2026-10-07** — Gitignored tree rows: 60% opacity.
- **2026-10-07** — File tree: indent columns don't shrink on narrow panels
  (labels truncate instead).
- **2026-10-07** — File tree indent guides + gitignore dimming (show muted,
  don't hide); `ignore` crate + `file_tree::{indent_guides,ignore}`.
- **2026-10-07** — Editor/gutter background = sidebar (matches file tree);
  Dockerfile/Containerfile detected (Bash grammar alias; status shows
  "Dockerfile"); `.dockerignore` → Bash.
- **2026-10-07** — Language aliases: `.env*` / ignore files → Bash; lockfiles →
  JSON/TOML/YAML; GraphQL highlight query patch (`assets/highlights/graphql.scm`)
  so `.gql`/`.graphql` are not plain white (kit ships empty highlights).
- **2026-10-07** — Project licensed GPL-3.0-only (`LICENSE`, `Cargo.toml`);
  `CONTRIBUTING.md` states forks OK, PRs not accepted.
- **2026-10-07** — Syntax tokens: Ayu Darker from
  [k4yt3x/zed-theme-ayu-darker](https://github.com/k4yt3x/zed-theme-ayu-darker)
  (GPL-3.0; `assets/themes/LICENSE`). Replaces MIT Ayu Dark / Gruvbox.
- **2026-10-07** — Syntax tokens: Ayu Dark (MIT from Zed's theme). Gruvbox
  removed. (Superseded same day by Ayu Darker.)
- **2026-10-07** — Dark mode only: removed light theme, View/title-bar toggle,
  and `AppConfig.dark_mode`. Syntax tokens were briefly Gruvbox Dark.
- **2026-10-06** — Title-bar sun/moon icon toggles light/dark (same as View
  menu); macOS title stays centred.
- **2026-10-06** — Editor/syntax colours: GitHub Dark + GitHub Light highlight
  themes (token colours only; editor chrome unchanged).
- **2026-10-06** — Enabled all GPUI Kit tree-sitter languages
  (`tree-sitter-languages`) and expanded `Language` detection accordingly.
- **2026-10-06** — File tree: full Material Icon Theme pack (1251 SVGs +
  `material-icons.json` associations) instead of a curated subset.
- **2026-10-06** — File tree Material icons rendered with `img()` so colours
  survive (GPUI `Icon`/`svg()` alpha-masks and tints).
- **2026-10-06** — File tree icons: curated Material Icon Theme subset
  (`assets/icons/material/`, MIT) via `file_tree::tree_icon`; Lucide kept
  for the rest of the UI.
- **2026-10-06** — View menu: trailing separator so macOS "Enter Full Screen"
  sits in its own section below font-size items.
- **2026-10-06** — Removed Next/Previous Tab from the View menu (the
  Ctrl+Tab / Ctrl+Shift+Tab shortcuts still work).
- **2026-10-06** — Pointer cursor on all clickable elements (dialog buttons,
  tabs, tree rows, destructive buttons); GPUI Kit only sets it for link/text
  buttons (docs/design.md §3).
- **2026-10-06** — Welcome screen: workspaces before folders ("Open Workspace…"
  first in Start; "Recent workspaces" above "Recent folders").
- **2026-10-06** — VS Code–style workspaces: multi-root folders, `.isengard-workspace`
  files (relative paths), Add Folder / Open / Save As / Close Workspace,
  root context menu, separate recent folders/workspaces lists, shared
  `open_choice_dialog`.
- **2026-10-06** — Added design rules doc. Extracted `destructive_icon_button`;
  the recent-folder remove × now matches the tab close × (red only on hover).
- **2026-10-06** — Welcome screen shortcut hint shows separate key caps (`⌘` `O`).
- **2026-10-06** — App logo (concept B, optically centred) on the welcome
  screen and as the app icon (macOS Dock at runtime, Windows .exe icon,
  cargo-bundle metadata).
- **2026-10-06** — Tab close button: muted ×, red only on hover; 12px right spacing
  matching the label padding.
- **2026-10-06** — Status bar is hidden entirely unless a file tab is active.
- **2026-10-06** — Ported the whole UI from egui/eframe to GPUI Kit 0.7.1
  (Tree, TabBar, Editor, Dialog, StatusBar, TitleBar, native menus). Switched
  to JetBrains Mono Nerd Font for UI and editor. Settings moved from eframe
  storage to a JSON file. Removed our own tree-sitter highlighter (GPUI Kit's
  Editor highlights). New: Save All, Edit menu, notifications.
- **2026-10-06** — Square (block) corners on all widgets, windows, menus.
- **2026-10-06** — Welcome screen with recent folders; file tree hidden until a
  folder is open; File > Open Recent / Close Folder.
- **2026-10-06** — Fix panic when closing the last tab via its × button.
- **2026-10-06** — Initial implementation of phases 1–4 on egui: layout, lazy
  file tree, tabbed editor, tree-sitter highlighting, save/close confirmation,
  shortcuts, status bar, persisted settings, `isengard <path>` CLI argument.
