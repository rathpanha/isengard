# Architecture

## Overview

Isengard is a **native desktop editor** written in Rust. One GPUI window hosts
a single `IsengardApp` entity. UI comes from **GPUI Kit** (Longbridge) on
**GPUI** (Zed). Language servers, the Claude Agent adapter, and Bun are
**not** linked into the binary — they are installed on demand under the app
data directory and talked to over stdio / ACP / subprocesses.

The README is install and license only. This file is the stack map.

### Stack

| Layer | What | Role |
| --- | --- | --- |
| OS window / GPU | GPUI (`gpui-pre` via Kit) | Event loop, rendering, focus, text system |
| Components | GPUI Kit 0.7.1 (`gpui-component`, vendored patch) | Editor, Tree, Dialog, menus, notifications, … |
| App | `IsengardApp` (`src/app/`) | Workspace, tabs, chrome, wires every subsystem |
| Syntax | Tree-sitter (Kit `tree-sitter-languages`) + Ayu Darker | Highlight scopes; not IntelliSense |
| IntelliSense | External LSP servers over stdio (`src/lsp/`) | Completions, diagnostics, rename, format (non-JS) |
| JDK | User-installed JDKs found by `src/jdk.rs`; picker in `src/app/java.rs` | Per-workspace project JDK (never downloaded by Isengard) |
| JS runtime | **Bun 1.4.4** (`src/runtime.rs`) | Package install, run npm-packaged CLIs, `bun fmt` |
| Agent | ACP host (`src/acp/`) + panel (`src/agent/`) | External agent process; default = Claude adapter |
| Terminal | `alacritty_terminal` + `portable-pty` (`src/terminal/`) | Bottom PTY panel (local adaptation, not crates.io gpui-terminal) |
| Git | System `git` CLI (`src/git/`) | Status, commit, pull/push, conflict sides — no libgit2 |
| Search | `ignore` + `regex` / `aho-corasick` (`src/search/`) | Project Find & Replace |
| Watch | `notify` (`src/watch.rs`) | Reload clean tabs; refresh tree + Git |
| Browser | CEF (Chromium) in a separate host process, `browser-host/` + `browser-proto/` (Linux, dev builds) | Shared in-app browser: off-screen frames over a mapped file, commands over a Unix socket; `adblock` for ads / trackers |
| Updates | GitHub Releases + minisign / SHA-256 (`src/update.rs`) | In-place / package / MacApp install kinds |

No Tokio in the process model: LSP client, ACP connection, and terminal I/O
use OS threads + `flume` (ACP runs `futures::executor::block_on` on its own
thread). Blocking HTTP for downloads is `ureq`.

### Process map

```text
┌─────────────────────────────────────────────────────────────┐
│  Isengard (one process, GPUI)                               │
│  ┌─────────────┐  ┌──────────┐  ┌─────────┐  ┌───────────┐ │
│  │ File tree   │  │ Editors  │  │Terminal │  │Agent panel│ │
│  │ Search/Git  │  │ + LSP UI │  │  panel  │  │           │ │
│  └──────┬──────┘  └────┬─────┘  └────┬────┘  └─────┬─────┘ │
│         │              │             │              │       │
│         │         LspHost       portable-pty   AgentConnection
└─────────┼──────────────┼─────────────┼──────────────┼───────┘
          │              │             │              │
          ▼              ▼             ▼              ▼
     disk / git     language       login shell    claude-agent-acp
                    servers                       (Bun runs the
                    (binaries or                  node shebang)
                     Bun scripts)
                          ▲
                          │  bun add / bun fmt / bun <script>
                     Bun (app-local → PATH → ~/.bun/bin)
```

### Browser host

Chromium cannot live in the editor process: each window is its own process
(`instance.rs`) and Chromium locks its profile, and linking libcef would stop
the editor starting without it. So `browser-host/` (binary `isengard-browser`,
its own crate with its own `[workspace]` and `target/`, **not** part of the
editor's build or CI) owns CEF; `browser-proto/` is the small crate both sides
share (JSON messages, frame-file layout).

```text
window A ─┐   JSON lines over <data dir>/isengard/browser/host.sock    ┌ CEF browser (windowless)
window B ─┼──▶ Navigate / Back / Forward / Reload / Resize / Mouse* /  │ + adblock engine
          │    Key / Wheel / Focus            ◀── State / Frame / Blocked ┘
          └─ read pixels from <data dir>/isengard/browser/frame.bgra (mmap, BGRA,
             16-byte header: seq u64, width u32, height u32; seq written last)
```

Window-specific answers: every client has an id; commands run with
`CURRENT_CLIENT` set, and `send_current` / `send_to` reply to that window alone
(context menu entries, copied image, "Saved"). Other events (`Tabs`, `Cursor`,
`Blocked`, frames) go to everyone. Right-click: CEF's `run_context_menu` is
answered by cancelling its own menu and sending `Event::ContextMenu` — entries
(`MenuEntry` / `MenuAction`) computed from the `ContextMenuParams`; the window
draws them with `PopupMenu` and runs the pick (clipboard text and the save
dialog are the window's; image copy and downloads the host's:
`download_image` → `clip.png` → `Event::CopyImage`; `start_download` with the
path remembered in `SAVES`, picked up in `on_before_download`). `can_download`
must return 1 or every download is refused. Favicons: the host downloads the page icon (`on_favicon_urlchange` → `download_image`, posted via `on_ui`) to `favicons/<hash>.png` and sends the path in `TabInfo.favicon`. Pinned tabs: `TabInfo.pinned`,
sorted first, saved to `pinned.json` (not while closing, or shutdown would
empty it). `as_png` needs real width / height out-parameters (`None` returns
nothing). The page's cursor comes from `on_cursor_change` → `Event::Cursor`.
`config.json` `browser` holds `search_engine` / `search_url` (`config::BrowserSettings`).

Tabs: the host keeps a list of browsers (`TABS`, UI thread only) and a
shared `Meta` (tab infos + active id) that every window is sent whole as
`Event::Tabs` after any change. Commands `NewTab` / `SelectTab` / `CloseTab`
manage them; all other commands act on the active tab. Only the active tab
paints into the frame file (others are `was_hidden`; selecting one repaints it
with `invalidate`). Never hold the `TABS` borrow across a CEF call:
`close_browser` runs `on_before_close` synchronously (that panicked once).

DevTools: CEF's `show_dev_tools` cannot render off-screen ("Windowless
rendering is not supported for this DevTools window", also with Alloy style),
so the host starts CEF with `remote_debugging_port` set to a free loopback
port picked per run (`DEBUG_PORT`). `devtools()` looks the active page up in
`/json/list` (by url + title), then opens `…/devtools/devtools_app.html?ws=…`
(bundled frontend; `inspector.html` adds a screencast pane) as a second
windowless browser (`DevClient`, `DEVTOOLS`) painting into `devtools.bgra`
(`Event::DevToolsFrame`). Window input for it is wrapped in
`Command::DevToolsInput`. Tab switches close it. After the frontend loads
(`DevLoad`, `DEVTOOLS_THEME`) the host injects a script that pins its
`uiTheme` to dark (one reload per run: the port, hence the localStorage
origin, changes every run) and overrides `--color-ref-{primary,secondary,
neutral-variant}*` with grays. Mobile view (`Command::Mobile`, `MOBILE`) is
`Emulation.*` DevTools-protocol calls through `execute_dev_tools_method`
(`emulate_mobile`: mobile metrics with the real size, user agent + client
hints, touch, mouse→touch) on every tab, and on tabs created later; the
window lays the page out 390 px wide so the frame is phone-sized. Any local process can reach
that port and so the browser's sessions; that is the cost of docking.

The first window to open the Browser tab spawns the host (own process group,
so it outlives that window); later windows just connect, and a new client is
sent the current page state and frame. The host binds the socket first and
exits if another host answers. It quits 8 s after the last client leaves.
Size: the window that last resized (or was clicked / scrolled) owns the view
size; the others draw the same frame scaled. `src/browser/` is the editor
side: `client.rs` (find / spawn / connect, frame file → `RenderImage`),
`view.rs` (`BrowserView`: toolbar + page + input forwarding), `url.rs`
(address-bar rules); `app/browser.rs` shows / hides it in the editor area.
Resource requests go through `ResourceRequestHandler::on_before_resource_load`
→ `adblock::Engine` (Brave) over EasyList + EasyPrivacy cached in
`…/browser/filters/`; main-frame navigations are never blocked.

**Build and run (Linux, dev):**

```sh
cd browser-host
CEF_PATH=$HOME/.local/share/isengard-dev/cef cargo build   # first build downloads CEF (~300 MB) and needs cmake
cd .. && cargo run -- /path/to/folder                       # finds browser-host/target/{debug,release}/isengard-browser
```

`CEF_PATH` keeps the download outside `target/` (so `cargo sweep` does not
force a re-download). The host build copies `libcef.so`, the `.pak` files and
`locales/` next to the executable and links with an `$ORIGIN` rpath; CEF's own
subprocesses re-run the same binary. The editor looks for the host at
`ISENGARD_BROWSER_HOST`, then beside its own executable, then (debug builds)
`browser-host/target/…`. `cargo test` in `browser-proto/` and `browser-host/`
covers the protocol and the ad-block rule check.

### What ships in the binary vs on disk

| In the app binary | Installed later under app data |
| --- | --- |
| GPUI Kit UI, fonts, Material file icons, theme | Bun (pinned recipe) |
| Editor, tree, search, git UI, terminal UI | Language servers (`…/lsp/bin` + `…/lsp/pkg`) |
| LSP / ACP *clients* | `@agentclientprotocol/claude-agent-acp` (`…/agents/claude`) |
| Update verifier (minisign pubkey) | Bun package cache (`…/runtime/bun-cache`) |

Resolve order for tools: **app-local first**, then system `PATH` (Bun also
checks `~/.bun/bin`). Install never runs `npm -g` / brew / pip / rustup into
the user toolchain.

### On-disk layout

| Path | Contents |
| --- | --- |
| `dirs::config_dir()/isengard/config.json` | Settings, recents, sessions, update check stamp (macOS: Application Support) |
| `dirs::data_dir()/isengard/lsp/` | `bin/` wrappers + `pkg/` installs (servers + Bun) |
| `dirs::data_dir()/isengard/agents/claude/` | Claude ACP adapter (`bun add --cwd`) |
| `dirs::data_dir()/isengard/agents/cursor/` | Cursor Agent CLI (pinned lab tarball; `agent.command = "cursor-agent"`) |
| `dirs::data_dir()/isengard/runtime/bun-cache/` | Bun install cache (not `~/.bun/install/cache`) |
| `dirs::data_dir()/isengard/browser/` | Shared browser host: `profile/` (Chromium cookies / cache), `filters/` (EasyList, EasyPrivacy), `pinned.json`, `host.sock`, `frame.bgra`, `clip.png` (image being copied) |
| `<folder>/.isengard-workspace` | Multi-root workspace JSON (optional) |

### Subsystems at a glance

- **Workspace / tabs** — multi-root folders, preview tabs, session restore in
  `config.json`; one window, one `IsengardApp`.
- **Format** — `bun fmt` for js/ts/json/css/html/yaml/md; other languages use
  the attached language server; format-on-save defaults on.
- **Agent** — Agent Client Protocol; default adapter installed with Bun;
  OAuth / plan usage talk to Claude’s APIs using the user’s Claude Code login
  (no API key stored in Isengard).
- **Vendoring** — `vendor/gpui-component` patches Kit (completion popover,
  macOS native menu fallback, instant dialogs, Input context-menu append).
  See [vendor/README.md](../vendor/README.md). Do not depend on crates.io
  `gpui-terminal`.

Details, source map, conventions, and pins follow below. Feature truth and
gaps live in [status.md](status.md); UI rules in [design.md](design.md);
attribution in [credits.md](credits.md).

## Development setup

Stable Rust via [rustup](https://rustup.rs/). First `cargo run` compiles GPUI
and takes several minutes; later builds are fast. The `block v0.1.6`
future-incompat notice comes from a dependency — ignore it.

```sh
cargo run                       # welcome screen; isengard must be warning-free
cargo run -- /path/to/folder    # open a folder
cargo run -- /path/to/file.js   # open a file (+ parent folder)
cargo check                      # agents: after src/ edits — zero isengard warnings
cargo test                       # CI uses RUST_TEST_THREADS=1 (FakeAgent TLS races)
cargo clippy --all-targets      # must be warning-free
cargo build --release
```

**Linux packages (first release target):** after `cargo build --release` on
Linux, `./scripts/package-linux.sh` (needs [nfpm](https://nfpm.goreleaser.com/))
writes `.deb`, `.rpm`, and a `.tar.gz` under `dist/linux/`, plus `SHA256SUMS`.
Version comes from `VERSION` or `Cargo.toml`. Contents: `/usr/bin/isengard`,
`.desktop` + hicolor icon for `app.isengard.edtir`, `LICENSE` / credits under
`/usr/share/doc/isengard/`. Tag `v*` runs
[`.github/workflows/release.yml`](../.github/workflows/release.yml)
(tag must equal `Cargo.toml`; notes = `docs/releases/<tag>.md`) and attaches
those assets to a GitHub Release.

On macOS, `./scripts/package-macos.sh` builds `Isengard.app` (hand-assembled
from `packaging/macos/Info.plist.in`, `Isengard.icns`, a `lipo` universal binary
of `aarch64`/`x86_64-apple-darwin`; `TARGETS=…` overrides) and writes
`isengard-<ver>-macos-universal.{tar.gz,dmg}` + `SHA256SUMS` under
`dist/macos/`. In CI the two architectures compile in parallel (`macos-build`
matrix, uploads binaries); the `macos` job (runner `macos-15`) then runs the
script with `PREBUILT_DIR` set, so it only does `lipo` + sign + dmg. Tests and
clippy run once per OS in a separate parallel `check` job (Linux + macOS), not
inside the packaging jobs. The `macos` job feeds the shared `publish` job, which
runs only when `check`, Linux, macOS **and** Windows all succeeded (no release with a missing platform; if one job fails or
is cancelled, "Re-run failed jobs" on the run keeps the others' artifacts).
There is **no Apple Developer ID / notarization** (costs $99/yr), so:
- The app must still be code-signed (Apple Silicon refuses unsigned code). A
  *self-signed* certificate (`scripts/create-macos-cert.sh`, one time) is used
  so the signature identity is stable across releases — the Keychain's "Always
  Allow" for the Claude Code token then survives updates. Secrets
  `MACOS_CERT_P12` (base64 `.p12`) / `MACOS_CERT_PASSWORD`;
  `scripts/ci-macos-keychain.sh` imports it into a throwaway keychain and marks
  it trusted for code signing (codesign ignores untrusted identities). Without
  the secret the build is signed ad-hoc (`-`) and the Keychain re-asks after
  each update. Back the `.p12` up: a new certificate = a new identity.
- Gatekeeper blocks quarantined (browser-downloaded) copies until the user does
  System Settings > Privacy & Security > Open Anyway. Files fetched by `curl`
  or written by the app's own updater are not quarantined, so
  `scripts/install-macos.sh` (curl one-liner in the README) and in-app updates
  run without any prompt. `install-macos.sh` embeds the minisign public key —
  keep it equal to `update::PUBLIC_KEY`.

A Finder / Dock launch on macOS gets a bare `PATH`, so terminal tools
(`oh-my-posh`, Homebrew, …) and any leftover `#!/usr/bin/env node` shim fail
while `cargo run` works. `shell_env::import_login_path` (first thing in `main`)
reads the login shell's `PATH` (`$SHELL -ilc`, markers around `$PATH`), merges
it in front of the current `PATH` and `set_var`s it — skipped when stdin is a
tty (started from a terminal). The shell start-up (~1 s) is paid once: the
result is cached in `<cache dir>/isengard/login-path`, later launches apply the
cache instantly and refresh it from a background thread for the next launch.
The interactive terminal also starts its shell with `-l` on macOS
(`terminal/pty.rs`) so `~/.zprofile` runs, like Terminal.app. Linux needs
neither: desktop sessions already pass the login environment to launched apps.
(The agent adapter and npm-packaged LSPs now run on Bun via `runtime::run_on_bun`;
PATH import still matters for other CLI tools.)

Agents: see `.cursor/rules/cargo-warning-free.mdc`. Finish no `src/` task while
`cargo check` still prints `isengard` warnings — fix the code; do not disable
or filter warning output. `block v0.1.6` is upstream, not this package.

Settings: `dirs::config_dir()/isengard/config.json` (macOS:
`~/Library/Application Support/isengard/config.json`). Delete to reset.
Several Isengard processes share this file, so `AppConfig::save` is a locked
three-way merge (`config.json.lock`; `AppConfig::sync_to`): under the lock it
re-reads the file and keeps only the keys (and, inside `sessions`, only the
session keys) this process changed since it last read/wrote it (`disk_base`),
takes everything else from disk, writes, and adopts the result.
`refresh_from_disk` does the read half (called from `restore_session`). Opening
a folder/workspace that another process already has open raises that window
(`instance::forward_to_running`) instead of opening it twice.

### macOS

1. Xcode Command Line Tools (`xcode-select --install`).
2. Rust via Homebrew's keg-only `rustup` (or rustup directly). If `cargo` is
   missing after Homebrew install:

   ```sh
   export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
   ```

3. App icon: automatic at runtime (`branding::set_dock_icon`) for `cargo run`.
   Bundled `.app` builds (`scripts/package-macos.sh`) use `Isengard.icns`;
   the `[package.metadata.bundle]` table in `Cargo.toml` is only for an
   optional manual `cargo bundle`.
4. Release builds for both architectures need
   `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.

### Linux (Fedora example)

1. Rust: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`, then
   `source "$HOME/.cargo/env"` (or open a new shell).
2. Link/build deps (adjust names on Debian/Ubuntu — usually `*-dev` instead of
   `*-devel`):

   ```sh
   sudo dnf install -y gcc clang cmake pkgconf-pkg-config \
     fontconfig-devel freetype-devel \
     libxkbcommon-devel libxkbcommon-x11-devel \
     libxcb-devel libX11-devel libXcursor-devel \
     wayland-devel alsa-lib-devel openssl-devel
   ```

3. App icon:
   - **X11:** automatic via `WindowOptions::icon` (`icon-1024.png`).
   - **Wayland:** one-time user `.desktop` + hicolor icon so the compositor can
     match `app_id` (`app.isengard.edtir`):

     ```sh
     ./scripts/install-dev-icon.sh   # or install-linux-dev-icon.sh
     ```

     Re-run if you move the repo (Exec path is absolute to `target/debug/isengard`).

### Windows

1. [rustup](https://rustup.rs/) with the **MSVC** toolchain
   (`x86_64-pc-windows-msvc`), not GNU.
2. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
   with the **Desktop development with C++** workload (MSVC + Windows SDK).
   Needed for linking GPUI and for `embed-resource` / `rc.exe` (`.exe` icon).
3. In a **Developer PowerShell** or a shell where `cargo` and the MSVC tools are
   on `PATH`:

   ```powershell
   cargo run
   ```

4. App icon: automatic — `build.rs` embeds `assets/logo/Isengard.ico` into every
   Windows binary (`cargo run` / `cargo build`). No install script. Optional
   reminder: `.\scripts\install-dev-icon.ps1`.
5. Release builds are GUI-subsystem (`windows_subsystem = "windows"` in
   `main.rs`, release only) so no console window opens behind the editor.
   Do **not** use `+crt-static` for shipping (v0.2.12 did; GPUI/D3D then
   crashed on open with no dialog). Instead `scripts/package-windows.ps1`
   copies the MSVC CRT DLLs (`vcruntime140.dll`, `vcruntime140_1.dll`,
   `msvcp140.dll`) from the VS redist folder into the zip beside
   `isengard.exe`, and `install_windows_exe` extracts those top-level files
   on update. `.\scripts\package-windows.ps1` writes
   `dist\windows\isengard-<ver>-windows-x86_64.zip` (`isengard.exe`, CRT DLLs,
   `LICENSE`, `credits.md`); the workflow's `windows` job (`windows-latest`)
   builds and packages only — tests/clippy run on the Linux and macOS jobs
   because the suite assumes Unix paths in places.

**Windows distribution has no code-signing certificate** (costs money). A
browser-downloaded zip gets SmartScreen's "Windows protected your PC"
(More info > Run anyway); files fetched by PowerShell or written by the app's own
updater carry no internet mark. So `scripts/install-windows.ps1`
(`irm … | iex`, README) checks SHA256SUMS (+ minisign when installed), unpacks
into `%LOCALAPPDATA%\Programs\Isengard` (no admin; each existing file is renamed to `<name>.old` before the new one is copied, because a running process locks loaded DLLs), adds a Start Menu shortcut
and the folder to the user `PATH`. It embeds the minisign public key — keep it
equal to `update::PUBLIC_KEY`. In-app updates (`InstallKind::WinExe`,
`classify_windows`: writable folder and not a `target\` build) extract
`isengard.exe` and other top-level zip files (CRT DLLs, LICENSE, …) from
`…-windows-x86_64.zip` to `<name>.update`, then rename each existing file
(the running exe and the CRT DLLs it loaded) to `<name>.old` (Windows allows
renaming, not overwriting, a file in use), move the new ones in, restore all on
failure, then restart; `cleanup_old_exe` removes `*.exe.old` / `*.dll.old` at
the next launch. Free signing is possible later through the SignPath
Foundation (open-source projects) — not applied for yet.

### App icon matrix (`cargo run`)

| Platform | Mechanism |
| --- | --- |
| macOS | `branding::set_dock_icon` (runtime Dock image) |
| Windows | `.exe` resource via `build.rs` + `assets/windows/isengard.rc` |
| Linux X11 | `WindowOptions::icon` |
| Linux Wayland | `WindowOptions::app_id` + `scripts/install-dev-icon.sh` |

`./scripts/install-dev-icon.sh` detects the OS and either installs (Linux) or
prints that nothing is needed (macOS / Git Bash on Windows).

## Source tree

```
src/
├── main.rs              app bootstrap: ExtraIcons + gpui_kit::init, fonts,
│                        theme, key bindings, menus, window
│                        (QuitMode::LastWindowClosed); calls shell_env first
├── app/                 IsengardApp entity (one GPUI view; split by concern)
│   ├── mod.rs           struct + `new`, shared types (`Switch`, `SidebarView`)
│   ├── actions.rs       `actions!`, tab path actions, key bindings, menu bridge
│   ├── agent.rs         Agent panel toggle, Claude↔Cursor switch, OS attach, login → terminal
│   ├── bun.rs           first-run Bun setup dialog (Install / Quit)
│   ├── tab.rs           `EditorTab` / `TabBody` / `DiffKind`
│   ├── workspace.rs     open/switch/persist workspace, recents, titles
│   ├── session.rs       session + window geometry restore/persist
│   ├── files.rs         open/save/close tabs, untitled, font/preview
│   ├── tree.rs          inline create/rename/delete in the file tree
│   ├── lsp.rs           LSP attach, install/remove UI, event pump, format-on-save
│   ├── search.rs        project search/replace + selection soft-highlight
│   ├── git.rs           Source Control diff/conflict tabs
│   ├── watch.rs         watcher pump: reload clean tabs, refresh tree + Git
│   ├── terminal.rs      bottom PTY panel show/create/cwd
│   ├── java.rs          JDK picker, Run tasks / services / run configs, start·stop·restart
│   ├── java_project.rs  tree New ▸ Java type / package / module, copy names, move refactor
│   ├── java_menu.rs     Maven / Gradle / Services status-bar popovers (accordion rows)
│   ├── env_editor.rs    `EnvEditor` table entity + effective env, global dialog, preview, missing-placeholder warning
│   ├── terminal_cwd.rs  multi-root “Open Terminal in…” picker
│   ├── browser.rs       show / hide the Browser in the editor area
│   ├── chrome.rs        sidebar toggle, About, config, quit
│   ├── update.rs        update / download / password-install / restart dialogs
│   ├── render.rs        title/sidebar/editor/status-bar paint + `Render`
│   ├── welcome.rs       welcome screen (start actions + recent folders)
│   └── ui_tests.rs      headless `#[gpui_kit::test]` coverage (Harness)
├── browser/             Browser tab (editor side; no CEF here)
│   ├── client.rs        find / spawn / connect to the host; frame file → image
│   ├── view.rs          BrowserView: toolbar, page image, input forwarding
│   └── url.rs           address bar: URL vs host name vs search
├── update.rs            release lookup (GitHub API), install-kind detection,
│                        asset pick, download + minisign/SHA-256 verify,
│                        in-place / MacApp / WinExe / package install (no UI)
├── instance.rs          single window per folder/workspace: registry in
│                        `<data dir>/isengard/instances/<pid>` + loopback "raise"
│                        listener; `main` forwards a CLI path and exits on `ok`
├── watch.rs             `FsWatcher`: non-recursive watches per dir (skips
│                        `node_modules`/… so Linux inotify does not blow up)
│                        → flume of `FsChange`
├── notify.rs            agent-done OS notification + sound (Linux / macOS;
│                        Windows: PowerShell toast + SoundPlayer, untested)
├── shell_env.rs         macOS: merge login-shell PATH for Finder launches
├── theme.rs             bundled font loading + Theme overrides (font, radius 0, sizes)
├── branding.rs          logo mark, APP_ID, Dock / window icon helpers
├── menus.rs             native menus + AppMenuBar (Windows/Linux)
├── config.rs            AppConfig (serde JSON) + recents + sessions + window geometry
├── process.rs           `process::command`: `Command::new` + Windows `CREATE_NO_WINDOW`;
│                        spawn every console child through it (GUI-subsystem builds);
│                        `git_command`: same + for push/pull/fetch/clone on unix,
│                        `SSH_AUTH_SOCK` read once from `$SHELL -ic` (prewarmed in a
│                        thread at startup; desktop launches miss `~/.bashrc` exports)
├── runtime.rs           Bun, the only JS runtime: `bun_path` (app-local → PATH →
│                        `~/.bun/bin`), `run_on_bun` (rewrites a `#!…node` script,
│                        or our `lsp/bin` sh wrapper around one, to `bun <script>`),
│                        `bun_fmt` (`bun fmt --stdin-filepath`), `bun_cache_dir`
├── workspace/           Workspace model (roots + optional `.isengard-workspace`)
│   ├── mod.rs           naming, root_for/relative_label, load/save
│   └── settings.rs      overlay workspace `settings` onto AppConfig
├── editor/
│   ├── document.rs      read_text / write_text / file_name / is_image
│   ├── language.rs      Language enum: from_path, highlighter_name, display_name
│   ├── highlights.rs    patches weak GPUI Kit highlight queries (GraphQL, TSX)
│   ├── indent.rs        `detect_indent`: per-file tabs / 2 / 4 / 8 (footer, LSP format)
│   ├── selection_matches.rs  soft-highlight other occurrences of the selection
│   └── tabs.rs          TabList<T>: order/activate/reorder (unit-tested)
├── java_project.rs      source roots / packages / module detection, new-type + module
│                        templates, text refactor after a move (pure, unit-tested)
├── env_vars.rs          EnvVar model, `.env` parse, validate, merge, placeholder scan (pure)
├── java_tasks.rs        Maven/Gradle detection, task list, terminal command line
├── jdk.rs               JDK discovery (`release` files), choice, Java-project detect
├── lsp/                 Language Server Protocol (IntelliSense)
│   ├── host.rs          workspace servers, didOpen/Change/Close, diagnostics pump
│   ├── client.rs        stdio JSON-RPC client (flume + background thread)
│   ├── bridge.rs        Kit Completion/Hover/DefinitionProvider + showDocument
│   ├── registry.rs      Language → default ServerSpec + config overrides
│   ├── install.rs       app-local download / resolve (bin then PATH); Bun + jdtls recipes
│   ├── java.rs          jdtls launch: server JDK (21+), runtimes, -Xmx, -data dir
│   ├── library.rs       `jdt://` library sources → read-only cache files
│   ├── watched.rs       `didChangeWatchedFiles` params (files changed behind the server's back)
│   ├── progress.rs      server start-up reports (`language/status`) → status-bar text
│   ├── crash_tests.rs   (test) fake server that dies → exit event → marked failed
│   ├── features.rs      (test, ignored) 13 editor-job checks on a real Maven project
│   ├── baseline.rs      (test, ignored) jdtls on a real Maven project: import / RSS / diagnostics
│   ├── edits.rs         apply TextEdit / WorkspaceEdit to buffers
│   ├── protocol.rs      Content-Length framing
│   └── uri.rs           file:// path ↔ Uri
├── acp/                 Agent Client Protocol host (no UI)
│   ├── client.rs        `AgentConnection`: own thread, `block_on`, flume
│   │                    commands in / `AgentEvent`s out (+ reply senders)
│   ├── registry.rs      `config.agent` command, else built-in Claude Agent
│   ├── install.rs       app-local agents: Claude `bun add --cwd …/agents/claude`;
│   │                    Cursor CLI tarball into `…/agents/cursor/`
│   ├── files.rs         `slice_lines` for `fs/read_text_file` ranges
│   └── testing.rs       (tests) in-memory `FakeAgent` + `install` hook
├── agent/
│   ├── panel.rs         `AgentPanel`: transcript, tool cards, permissions,
│   │                    composer (`@` / `/`), settings, Opus Plan / Improve
│   ├── limits.rs        Claude plan usage via OAuth; token refresh + cache
│   ├── mention.rs       `@` query parse + workspace file/folder listing
│   ├── slash.rs         `/` slash-command parse + filter (ACP catalog)
│   └── prompt.rs        `Attachment` → ACP `ContentBlock`s from prompt caps
├── file_tree/
│   ├── node.rs          FsNode (File/Dir), lazy load_one_level, set_expanded, find_mut
│   ├── ignore.rs        GitIgnoreIndex — dim gitignored paths (show, don't hide)
│   ├── indent_guides.rs vertical tree lines from flat entry depths
│   ├── icons.rs         Material Icon Theme (full set) → tree_icon(path, …)
│   └── java_kind.rs     .java head sniff → class/interface/enum/… icon
├── search/              project Find & Replace (sidebar Search view)
│   ├── engine.rs        parallel WalkBuilder + regex/aho-corasick; cancel;
│   │                    size/ext/dir skips; open-buffer override; replace
│   └── panel.rs         SearchPanel UI (inputs, toggles, capped results)
├── git/                 minimal Source Control (sidebar Git view)
│   ├── engine.rs        CLI `git`: discover, porcelain, `RepoOp`,
│   │                    commit/pull/push/discard, accept ours/theirs,
│   │                    write resolved conflict, marker guard,
│   │                    `file_sides` / conflict stages
│   ├── diff_highlight.rs line ranges + conflict hunks via `similar`
│   └── panel.rs         GitPanel: stacked repos, conflict banner, list
├── terminal/            bottom integrated PTY panel (adapted from gpui-terminal)
│   ├── panel.rs         TerminalPanel: Kit chrome, show/hide, restart on switch; task
│   │                    tabs (group / instance, `TaskPhase`, port + readiness sniffing,
│   │                    stop closes the tab) and the `TaskExited` event
│   ├── pty.rs           portable-pty session + default shell / cwd
│   ├── view.rs          TerminalView: paint, select/copy/paste, URL click
│   ├── state.rs         alacritty_terminal Term wrapper
│   ├── render.rs        cell → GPUI paint (selection invert)
│   ├── links.rs         URL detect + open (Ctrl/Cmd+click; follows soft-wrapped rows)
│   ├── input.rs         keystroke → bytes
│   ├── colors.rs        ANSI / theme palette
│   └── …                mouse, box_drawing, clipboard, event
└── ui/
    ├── components.rs    shared compositions encoding docs/design.md rules
    │                    (center_dialog)
    ├── file_tree.rs     FileTreePanel: FsNode -> TreeItem sync, TreeEvent handling, render;
    │                    tree path actions (RenamePath, DeletePath, NewFileIn, …)
    └── tab_drag.rs      editor/terminal tab drag payloads + preview
```

## How it fits together

- `gpui_kit::open_window` wraps `IsengardApp` in a `Root` (needed for dialogs,
  notifications, tooltips, menus). Never add a second Root.
- **Actions**: declared with `actions!(isengard, [...])` in `app/actions.rs`,
  bound in `app::init` (`secondary-*` = Cmd on macOS, Ctrl elsewhere), handled
  by `.on_action(cx.listener(..))` on the root div, which `track_focus`es
  `IsengardApp::focus_handle`. Actions only reach the handlers if focus is
  inside the view — `focus_active_editor` refocuses the editor or the root.
  A global `Quit` fallback in `app::init` quits without checking (used when a
  dialog holds focus). Action types are re-exported at `crate::app::*` for
  menus/UI. New `IsengardApp` methods go in the matching `app/*.rs` concern
  file (child `impl` blocks can touch private fields); do not grow `mod.rs`.
- **Tabs**: `TabList<EditorTab>`; each `EditorTab` owns an `Entity<EditorState>`
  plus two subscriptions: `InputEvent::Change` → mark modified (+ LSP
  `didChange`), and `observe` → re-render (keeps Ln/Col current).
- **LSP**: `IsengardApp::lsp` (`LspHost`) resolves `Language` +
  `AppConfig.lsp` via `lsp::registry::resolve` (built-in defaults +
  per-language enable/command/args). Spawn uses `lsp::install::resolve_command`
  (**app-local** `data_dir/isengard/lsp/bin` first, then system `PATH`).
  Lazy-start on first matching file open; full-document `didChange`;
  `publishDiagnostics` → Kit `diagnostics_mut`. Providers hang on
  `EditorState::lsp_mut()`. Cross-file go-to-def uses Kit `show_document` →
  deferred `open_file` + cursor (never nest entity updates inside the editor
  lease — that panicked). Workspace switch shuts servers down. No Tokio — stdio
  + flume like the terminal. Start is async so the status bar can show yellow
  while spawning. Missing server → Install dialog (`lsp::install` download
  recipes) or toast. Status bar: one icon → short Popover
  (`catalog_servers(focus)` = known/live + active-tab language only — not the
  full registry). Install writes under `…/isengard/lsp/` (ureq + archive
  extract, or `go install`/`bun add --cwd` scoped to that tree — never
  global `-g`/brew/pip/rustup). Remove → `remove_server` / `run_uninstall`
  (delete app-local bin + pkg only). Server map is hand-maintained in
  `lsp/registry.rs` + `lsp/install.rs`. Edit `config.json` by hand (no in-app open action;
  no settings panel).
- **Workspace**: `IsengardApp::workspace` is the source of truth for open
  folders; after changing it call `workspace_changed` (re-syncs the tree via
  `FileTreePanel::set_folders` and the titles) and `persist_workspace` (writes
  the file if there is one). Switching goes through `request_switch(Switch)` →
  optional "save untitled workspace" dialog → `confirm_unsaved_then` →
  `apply_switch` (persists session, closes tabs, records recents, restores
  the new workspace's session). Confirmations use
  `open_choice_dialog` (Cancel / secondary / primary).
  `RemoveWorkspaceFolder(PathBuf)` is a data-carrying action
  (`#[derive(Action)] #[action(namespace = isengard, no_json)]`) dispatched from
  the tree's context menu. Same pattern for `RenamePath` / `DeletePath` /
  `NewFileIn` / `NewFolderIn` (plus `ToggleMark` / `ClearMarks` — the Ctrl-click
  multi-selection lives on `FileTreePanel::marked` because Kit's `Tree` is
  single-select; row mouse-down dispatches them, `targets_for` /
  `selection_targets` resolve what an action applies to; plus `CutPath` / `CopyPath` / `PastePath`; the
  clipboard is `IsengardApp::tree_clipboard`, `FileTreePanel::set_can_paste`
  only gates the menu item; keys `secondary-x/c/v` in the `Tree` context). These are defined in `ui/file_tree.rs`
  (the dispatcher) and handled in `app/` — `ui/` never imports `app`. Blank-space New File/Folder uses a panel
  `ContextMenuExt` around the tree (row menus suppress it). A thin
  toolbar above the tree dispatches the same actions. Java rows: `FileTreePanel`
  caches a `DirInfo` (role icon + build-output dim) per folder, cleared on every
  `sync`; the folder menu builds a **New ▸** submenu (needs the vendored
  `Tree::context_menu` to pass `Context<PopupMenu>`) when the folder is in a
  source root or holds a build file; `NewJavaIn` / `NewPackageIn` / `NewModuleIn`
  reuse the inline `tree_edit` row (`TreeEditTarget::creating`); `rename_path` /
  `move_path` call `refactor_java_move` (background `java_project::refactor_moved`).
  A toolbar above the tree dispatches the same actions (parent from
  selection, else first root). Selection shortcuts bind only in the Kit
  `Tree` key context: `f2` rename; `delete` / `backspace` → OS Trash
  (`trash` crate).
- **File tree**: `FsNode` is the source of truth. Unloaded/empty directories get
  a disabled placeholder child (`"Loading…"` / `"(empty)"`) because GPUI Kit's
  `TreeItem::is_folder()` is just "has children". On `TreeEvent::Expanded` the
  node loads its children and the `TreeItem`s are rebuilt via `set_items`
  (selection is restored by id). Tree item ids are absolute paths. Row icons
  come from `file_tree::tree_icon` (full Material Icon Theme via `img()` +
  `material-icons.json`), not Lucide.   Create/rename/delete refresh the parent
  dir (or `workspace_changed` when a root moves/vanishes); open tabs under a
  renamed path are remapped. Inline rename / new-file / new-folder live on
  `IsengardApp::tree_edit` (`TreeEditTarget` + `InputState`); create injects
  a temporary `\0creating` row under the parent via
  `FileTreePanel::set_creating`.
- **Terminal:** `IsengardApp::terminal` is an `Entity<TerminalPanel>` (PTY
  session lazy on first show). When the tree is open, `v_resizable("editor-term-split")`
  is the right child of `main-split` (under editor only; tree full height).
  Without a tree, the same vertical split wraps the body. Panel omitted when
  minimized; `AppConfig.terminal_visible` + `terminal_height` restore open
  state and height (`resizable_panel().size`, saved on toggle / resize end).
  `apply_switch` restarts the shell in the first folder cwd (else home).
  Requires at least one workspace folder (hidden on welcome / Close
  Workspace). `ToggleTerminal` shows/hides existing tabs; `NewTerminal`
  always `add_session`. Multi-root create uses `pick_terminal_cwd` before
  `add_terminal_in`. Layout sizes live on `WorkspaceSession`
  (`sidebar_width` / `sidebar_visible` / `terminal_height`); resizable
  element ids include the session key so Kit state does not leak across
  folders. `ToggleSidebar` / `⌘B`/`Ctrl+B`.
- **Agent panel:** one `Entity<AgentPanel>` per folder/workspace **and**
  agent slot in `IsengardApp::agents` (key = `acp::panel_key` =
  session key + `\x1e` + `claude` / `cursor-agent` / custom command);
  `IsengardApp::agent` is the current one, shown as the right child of
  `h_resizable("agent-split-{session key}")` around the whole body (sidebar +
  editor + terminal) while a folder is open. `apply_switch` →
  `switch_agent_panel`: old panel `suspend()` (running turn continues; agent
  dropped when it ends → `Status::Suspended`, transcript kept), new panel
  reused from the map or created from that slot's saved chats / active /
  prefs (Claude also mirrors legacy `agent_chats` fields; empty prefs →
  global `AppConfig::agent_prefs`).   No `WorkspaceSession.agent` yet (and no custom global `agent.command`) →
  `Status::PickAgent` until Claude/Cursor is chosen; `SwitchAgent` / picker →
  `switch_builtin_agent` writes `sessions.*.agent` (not global
  `agent.command`), remounts, `begin_after_pick` (Install or connect).
  `launch_for_workspace` builds panel settings from the remembered slot +
  global silent/subagent prefs. `agent_visible` / `agent_width` / remembered
  agent / chat index / prefs live on `WorkspaceSession`; `ChatsChanged` /
  `PrefsChanged` from a background panel patch only those fields of its
  saved session. Header `SlidersHorizontal` Agent settings popover uses
  labeled rows (`Utility model → Model → Version`); `SettingsChanged` writes
  global silent / subagent model only (never launch `command`) and syncs
  those onto other cached panels.
  `AgentPrefs`
  = composer picks (config option id → select value / bool, plus legacy
  `modes` id), recorded in `set_config_value` / `set_config_bool` /
  `set_mode` and re-sent by `apply_prefs` on every `SessionOpened` (model
  first; values the agent no longer offers are skipped). Silent jobs copy
  chat configs then override Model when `agent.silent_model` is still
  offered. The panel owns `acp::AgentConnection`
  (lazy `ensure_started` on first show / restore / return) and pumps its
  events with `cx.spawn` + `recv_async` (tests: `try_recv` + scheduler timer
  — GPUI's test scheduler rejects cross-thread wakeups); a `generation`
  counter drops events from replaced connections. Chats:   after `Connected`
  the panel sends `SessionOpen::Resume(id)` when `transcript_of` is still
  that chat, else `Load(id)` (agent replays it as updates, user chunks
  merged into one bubble; **N Files** cards are not in ACP history — they
  live on `AgentChat.file_changes` and are spliced in after Load), else
  `New`. Turn end always emits `WorkspaceTouched` → `GitPanel::refresh`
  (fetch may only touch `.git/FETCH_HEAD`, which FS watch ignores; ref and
  HEAD changes are picked up by the watcher). One open chat per
  connection
  (`session/close` the previous); updates are filtered by session id;
  `opens_in_flight` ignores answers to superseded opens. Roots: the
  connection gets every workspace folder (`roots[0]` = session cwd, rest =
  `additional_directories` when the agent advertises the capability);
  built-in Claude sessions also send `_meta.claudeCode.options.settings`
  (`claude_session_meta`, `AgentLaunch::claude`) so Claude Code lists the
  `opusplan` alias for the OpusPlan Switch;
  `add_folders` / remove folder call `sync_agent_roots` → `set_roots`
  (reconnect + resume, deferred past a running turn). A new chat joins
  the index on its first prompt; a chat that fails to load is dropped from
  the index. The connection runs the SDK's
  connection future on a dedicated OS thread under
  `futures::executor::block_on` — no Tokio, and nothing blocks GPUI's
  executors. Requests that need the editor carry a flume reply sender and
  are answered from a task spawned on the SDK connection so streaming
  continues meanwhile; the panel re-emits file requests as
  `AgentPanelEvent`s for `app/agent.rs` (buffer-first read, write + reload
  tab). Auth: we advertise `auth.terminal`; `authRequired` (-32000) → login
  buttons run `<agent command> <method args>` via
  `TerminalPanel::add_command_session` (one-off tabs are not persisted).
  We do **not** advertise ACP client `terminal/*` — Claude Agent 0.94.0
  runs Bash in-process and never calls those methods. Transcript-footer
  `activity_label` shows the in-progress tool title (or Thinking / Writing)
  while a turn runs (header keeps the session title only). Composer
  attachments (`agent::mention` + `agent::prompt`): `@` opens a
  filtered file/folder menu from workspace roots (plain FS walk + `SKIP_DIRS`,
  not gitignore; each root gets a fair fuzzy-walk budget so secondary roots
  stay searchable; empty query lists roots + nested dirs + root files;
  trailing `/` browses a folder; else fuzzy, capped); pick emits
  `AttachPath` (buffer-first read; raster paths →
  `image_from_path` → ACP `image` + thumbnail; ICO/BMP/TIFF re-encoded to
  PNG for the wire). Paperclip →
  `prompt_for_paths` (OS multi-file; `directories: false` — folders via `@`)
  → same attach path (each image is a separate chip). Drag-drop onto the
  prompt (`TreeEntryDrag` / `EditorTabDrag` / external paths) and
  `⌘L`/`Ctrl+L` (`AddSelectionToAgent`: editor selection → `File` +
  `LineRange`, or whole buffer if empty; terminal selection → `Snippet`)
  use the same chip path. Composer mounts during
  `Starting`/`Opening` when a transcript exists (Send gated on `Ready`).
  Paste image/paths also become chips. `session/prompt`
  sends `Vec<ContentBlock>` (`resource` when `embeddedContext`, else
  `<context>` text, else `resource_link`; images when `image`). Caps from
  `AgentInfo` after `initialize`. Client `initialize` also sets
  `_meta.parameterizedModelPicker: true` so Cursor ACP advertises separate
  Model / Fast / Context / Effort `configOptions` (without it, Cursor
  collapses those into flat model-variant strings). Built-in Cursor
  defaults to `cursor-agent --force acp` (CLI Run Everything); the panel
  also auto-answers `request_permission` with AllowAlways/AllowOnce —
  Cursor Mode does not suppress those prompts. Blocking
  `cursor/create_plan` is typed in `acp/cursor_ext.rs` and surfaced as a
  plan card (**Build it** → nested accepted + Mode Agent). `apply_switch` calls
  `reset_agent_for_workspace` (drops the agent: the SDK kills its process
  group). Tests: `AgentConnection::spawn_with` takes any `ConnectTo<Client>`;
  `acp::testing::FakeAgent` serves `Channel::duplex` connections with shared
  chat state (new/load/resume/close/delete), and `acp::testing::install`
  makes panels on the test thread use it; `agent::prompt` unit-tests block
  assembly.
- **File watching:** `workspace_changed` → `restart_fs_watch` (new
  `watch::FsWatcher` over `workspace.folders()`, `fs_watch_gen` bump so an old
  pump stops; skipped under `cfg!(test)`). `FsWatcher::new` watches each root
  (cheap) then returns — it must **not** wait on a full tree walk (that used
  to beachball Open Folder on large trees). **macOS / Windows:** one
  `RecursiveMode::Recursive` watch per root. **Linux:** non-recursive watch on
  each root before ready, then walk descendants off the UI thread, never
  descending into `.git` / `node_modules` / `target` / `.next` / `dist` /
  `__pycache__` / `.venv` / `venv` (inotify is one watch per dir — recursive on
  a root would register under those trees and hit `max_user_watches`); new dirs
  get a watch on create. The pump task `recv_async`s, sleeps 300 ms, drains, then
  `apply_fs_changes`: per open text tab, compare disk with `saved` —
  equal → nothing, clean → `reload_open_file_from_disk` (keeps selection/
  scroll; undo still clears via Kit `set_value`), dirty → one warning in
  `disk_conflicts`, missing + clean → close tab, missing + dirty → warn and
  keep. Window activation runs `reconcile_open_tabs_with_disk`. Parents of
  create/remove/rename → `FileTreePanel::refresh_loaded_dirs`
  (`FsNode::refresh_children`: loaded dirs only — never `refresh_dir` here).
  Then `GitPanel::refresh`.
- **Updates:** `update.rs` (pure) + `app/update.rs` (UI). Startup check (≤1×/day,
  `config.updates.last_check`, off via `updates.check`, skipped under
  `cfg!(test)`) and Isengard > Check for Updates… call GitHub
  `releases/latest`; a newer, non-skipped version opens the availability dialog.
  `detect_install_kind`: dev `target/` build or unwritable dir → **Manual**
  (button opens the release page); exe under `/usr/bin` with dnf/zypper/apt →
  **Package** (download the `.rpm`/`.deb`, verify, then a dialog offers Copy
  command / Open in terminal — `sudo <mgr> install '<path>'` is *typed, not run*,
  so the user enters their own password); otherwise writable → **InPlace**
  (download tarball, verify, write `.isengard.update` beside the exe and rename
  over it; on macOS an `Isengard.app` whose parent folder is writable is
  **MacApp** — `install_app_bundle` unpacks `…-macos-universal.tar.gz` into a
  hidden sibling folder, `codesign --verify`s it, then swaps the whole bundle
  (old one moved aside, restored if the swap fails), then "Restart now" → `restart_into` sets `relaunch_exe`, goes through
  `confirm_quit`, and `quit()` re-spawns the exe on the open workspace/folder;
  plain Quit / window close clears the flag). Verification: `SHA256SUMS` +
  `SHA256SUMS.minisig` must verify against `update::PUBLIC_KEY`, then the asset
  hash must match; with an empty `PUBLIC_KEY` nothing is installed (link only).
  Release signing: `release.yml` signs `SHA256SUMS` with secrets
  `MINISIGN_KEY` / `MINISIGN_PASSWORD` (generate once with `minisign -G`, paste
  the public key line into `PUBLIC_KEY`; losing the key means shipping a build
  with a new key). Asset names are restricted to `[A-Za-z0-9._+~-]` because they
  reach a shell command.
- **Dialogs**: `window.open_dialog` with a `DialogFooter` of `Button`s; buttons
  capture a `WeakEntity<IsengardApp>` and call back into it. Always wrap with
  `ui::components::center_dialog` (Kit defaults to top ~10%; we centre). Close
  × buttons (tabs, recent rows, dialogs, toasts) use Kit's default ghost style
  — no custom red hover. Vendored `gpui-component` Dialog patch: no enter
  motion (`ANIMATION_DURATION = 0`), no panel drop shadow, and the host box is
  sized/positioned to the CSD content frame so the dim overlay cannot fill the
  transparent window-shadow padding on Linux. Same vendor: `Input` /
  `Editor::context_menu` receives the default Cut/Copy/… menu so callers can
  append (editor adds Add Selection to Agent) without rebuilding it.
- **Theme**: `theme::apply` always uses `ThemeMode::Dark` (it reloads the
  theme config) and then overrides fonts, sizes, `radius`/`radius_lg = 0`, and
  `highlight_theme` (Ayu Darker tokens + editor/gutter bg = `theme.sidebar` so
  it matches the file tree), `notification.placement = BottomRight`, and
  `notification.margins.bottom` above the status bar. Re-run it after any
  font-size change. `theme::text_view_style` applies that same highlight
  theme + editor background to Markdown `TextView`s (agent chat, preview).
  `theme.font_size` (14px) is the rem base for the whole UI;
  `mono_font_size` is the editor size from config.
- **Logo / icons** (`assets/logo/`): `logo.svg` is the master (1024, near-black
  tile with rounded corners, rx 229). `logo-mark.svg` is the shapes only (welcome screen,
  `branding::LOGO_MARK`). `icon-macos.svg` puts the tile on Apple's 824px grid
  with a transparent margin and the same rounded corners. Exports:
  `Isengard.icns`, `icon-1024.png` (macOS Dock, X11 window icon, cargo-bundle),
  `logo-512.png` (Linux hicolor via `scripts/install-dev-icon.sh`),
  `Isengard.ico` (Windows `.exe` via `build.rs` + `assets/windows/isengard.rc` +
  `embed-resource`). App id `branding::APP_ID` (`app.isengard.edtir`) is set
  on the window for Wayland `.desktop` matching. See **App icon matrix** above.
  Colors: tile `#0b0b0c`, mark `#ececec`, cursor `#f5a524`. The group is
  optically centred (halfway between bbox centre and area centroid). To
  re-export after editing an SVG: render PNGs with a transparent background
  using `resvg` (e.g. a tiny `resvg = "=0.45.1"` CLI; `qlmanage` fills
  transparency with white, don't use it), build the iconset sizes 16–512
  @1x/@2x, `iconutil -c icns`, and pack PNGs 16–256 into the .ico.
- **Fonts**: five JetBrains Mono Nerd Font weights are embedded with
  `include_bytes!` (~13 MB) and registered via `cx.text_system().add_fonts`.
  Family name: `"JetBrainsMono Nerd Font"`. Attribution and license paths:
  [credits.md](credits.md).

## Conventions

- Follow GPUI Kit's own agent guides (cloned docs: `skills/gpui-kit` in
  github.com/longbridge/gpui-component; online: https://gpui-kit.com/llms.txt,
  per-component `https://gpui-kit.com/component/<name>.md`). Key rules: never
  invent APIs — grep the crate source in `~/.cargo/registry/src/*/gpui-component-0.7.1`
  / `gpui-base-0.7.1` / `gpui-pre-0.3.8`; colors from `cx.theme()`, no raw
  hex/rgb; prefer rem-based helpers (`p_2()`, `gap_3()`) over `px(..)`.
- Repeated elements need domain-derived `ElementId`s (we use paths), not indexes.
- Side effects live on `IsengardApp`; UI modules take `Context<IsengardApp>` and
  call its `pub(crate)`/`pub` methods via `cx.listener`.
- Functions that build elements while `cx` is borrowed return `AnyElement`
  (edition 2024 `impl Trait` captures all lifetimes, which otherwise blocks
  later `cx` use).
- Errors: `anyhow` + `.with_context` in non-UI code; shown via
  `notify_error` (a `Notification::error`). Never `unwrap` on I/O.
- **Tests:** `use gpui_kit::*` brings in gpui's `test` macro, which shadows
  `#[test]`. In test modules of files that glob-import `gpui_kit`, import the
  needed items explicitly instead of `use super::*`.
- **UI tests:** `src/app/ui_tests.rs` drives the real `IsengardApp` headlessly
  (`#[gpui_kit::test]`, dev-dep `gpui-kit/test-support`): keystrokes via
  `window.input` / `press`, dialog buttons by id (`dialog-primary` /
  `dialog-secondary`), temp-dir fixtures. Under `cfg(test)`
  `AppConfig::default_path()` is `None`, so tests never touch the user config.
  Never block inside `background_spawn` (e.g. `flume::recv`): the test
  scheduler runs background tasks inline and hangs — use `recv_async`.
  `Harness::has` renders a frame first and only sees registered Kit controls
  (e.g. `Button` ids), not plain `div().id(..)`. The harness points
  `agent.command` at a missing path so tests never launch a real agent.
  **Required for every new/changed UI feature** in the same change — see
  [`.cursor/rules/ui-test-coverage.mdc`](../.cursor/rules/ui-test-coverage.mdc).
- Commits go on `master` (user's choice). Only commit when the user asks.
- Doc updates follow [README.md](README.md) (living topic file + one changelog
  bullet).

## Version pinning

`gpui-kit = "0.7.1"` pins an exact GPUI snapshot (`gpui-pre =0.3.8`). GPUI's API
changes between snapshots; upgrade `gpui-kit` as a whole and re-check every
API used here. Tree-sitter languages come from the `tree-sitter-languages`
feature (JSON is included via base `tree-sitter`). Detection lives in
`Language` in `editor/language.rs`. Direct dep `cc = "~1.2.1"` keeps
`tree-sitter-sequel` (SQL) resolvable against `embed-resource`. Terminal deps:
`alacritty_terminal = "0.25.1"`, `portable-pty = "0.9"` (plus `parking_lot`,
`flume`, `ropey` for the adapted view). Project search: `regex = "1"`,
`aho-corasick = "1"`, existing `ignore = "0.4"` (parallel `WalkBuilder`,
`require_git(false)`, `max_filesize`). Source Control shells out to system
`git` on PATH (no `git2`/`gix`). LSP: `lsp-types = "0.97"` (same as Kit) +
`url = "2"` for `file://` URIs; file watching: `notify = "8"`; servers are external (app-local download dir
and/or PATH — not inside the app binary). Download deps: `ureq`, `flate2`,
`tar`, `zip`, `xz2`; updates add `sha2` + `minisign-verify`. `AppConfig.lsp` holds the master switch and `languages`
map. Agent panel: `agent-client-protocol = "=3.4.0"` (feature `process`;
schema `=1.12.0` comes with it) + `futures = "0.3"`; the Claude adapter is
pinned in `acp/install.rs` (`CLAUDE_VERSION`). Upgrade both together — the
3.x API and the adapter change quickly, and docs online often show the
older 0.x/2.x API. Browser: `browser-proto` (path crate; `serde`, `dirs`) and `memmap2 = "0.9"` in the editor; the host pins `cef = "158.1.0"` (CEF 158.0.7 / Chromium 158, `cef-dll-sys` downloads the matching build), `adblock = "0.13"` **without** its default `single-thread` feature (the engine must be `Send`), `memmap2`, `ureq`. Upgrade `cef` as a whole and re-check the handler signatures. Do not depend on crates.io `gpui-terminal` — it targets a different GPUI;
our panel is a local adaptation.
