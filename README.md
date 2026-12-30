# Isengard

**The already configured editor.**

Cross-platform desktop code editor built in Rust on [GPUI Kit](https://gpui-kit.com).
Ships for **Linux** (`.deb`, `.rpm`, and a binary tarball), **macOS** (universal
`.dmg` / tarball, not notarized) and **Windows** (x86_64 zip, not code-signed).

## Why Isengard

- **Already configured** — format on save, per-file indent detection (and a
  tab size you can set per project from the footer), dark Ayu theme, Material
  file icons, and a file tree whose open parent folders stay pinned at the
  top as you scroll. Open a folder and work; edit `config.json` only
  when you want to change a default.
- **Workspaces that remember** — multi-root folders; tabs, sidebar, terminal
  layout, and agent chats restore per workspace.
- **Claude Agent built in** — Agent panel over ACP; Install from the panel.
  Update the adapter from Agent settings. It uses your Claude Code login (no
  API keys stored in Isengard). `@` files, permissions, and tool runs live in
  the UI (code blocks in replies have a copy button); Claude also shows plan
  usage and Opus Plan.
- **Model controls that matter** — pick the chat model, a separate utility
  model for quiet jobs (titles, Improve, Git Suggest), and Fast / Context /
  Effort (plus Opus Plan on Claude) without digging through the agent’s own
  settings; Fast, Effort and agent choices share one compact dropdown so the
  row fits a narrow panel.
- **Java without the setup** — Eclipse JDT LS IntelliSense (Lombok and
  MapStruct work), JDKs found on your machine with a per-workspace picker,
  Maven and Gradle tasks, and a Java sidebar view that starts, stops and restarts
  your `main` classes with their own environment variables (secrets masked).
  Their tabs get their own **Services** list in the terminal panel, apart from
  your shells. Quick fixes on `Alt+Enter`, per-type file icons (also in the New menu), new
  classes written with 2-space indents by default, Windows-aware Stop, and
  multi-module Maven services that rebuild their sibling modules on Start /
  Restart, once for all of them.
- **Docker containers in the sidebar** — every container on your machine,
  grouped by Compose project; start or stop one, or all of them. Uses your
  installed `docker` (the native Engine on Linux).
- **The rest of the daily loop** — multi-tab terminal (tabs in a resizable
  vertical list, with a choice of shell such as Git Bash or PowerShell),
  project search, and Source Control with stacked multi-root repos, all in
  the same window. A short sound tells you when a command fails (an agent
  command, a task, or a command in a terminal tab); switch it off in the Agent
  or Terminal settings.
- **See what it costs** — the footer shows the RAM and CPU (as a share of your
  whole machine) used by Isengard, everything it started and your running
  Docker containers; click for a breakdown per language server, service,
  container and terminal tab (a Next.js dev server, a Spring service, …).
- **Screenshots and a tray icon** — capture a display, window or region from
  the status bar (Linux uses your desktop's own dialog), mark it up with pen
  and crop, and it is already on the clipboard. The tray icon takes a region
  shot, raises the window or opens a folder without switching to Isengard first
  (stock GNOME needs the AppIndicator extension to show tray icons). The tray
  keeps running after you close the last window, with one icon shared by all
  open windows and goes to the window you used last; with no window open, a
  screenshot is taken first and the window opens afterwards, so it never covers what you wanted to capture. The window
  comes to the front on its own on Linux, macOS and Windows; where Wayland
  still refuses, a "Screenshot ready" notification follows and clicking it
  brings the window forward.
- **Several windows, one config** — one window per folder (opening it again
  raises the existing one; after you close the last window, launching Isengard
  or clicking its Dock icon reopens a window instead of starting a second
  process). On macOS, right-click the Dock icon for **New Window**; the tray
  menu has the same item on every platform. And `config.json` saves merge instead of
  overwriting, so chats, tabs, and unsaved text survive many windows.
- **Tools stay in the app** — Bun, language servers, and agent adapters
  (Claude) install under Isengard’s data folder — not `npm -g` / brew into
  your toolchain. Bun also formats
  JS/TS/JSON/CSS/HTML/YAML/Markdown on save.
- **Linux, macOS, and Windows** — Check for Updates… where the install allows.

What works and what is still rough: [docs/status.md](docs/status.md).

## Install (Linux)

Grab the asset for your CPU from the
[GitHub Releases](https://github.com/rathpanha/isengard/releases) page.

| Distro family | Package |
| --- | --- |
| Debian / Ubuntu / Mint / … | `isengard_*_amd64.deb` (or `_arm64`) |
| Fedora / RHEL / openSUSE / … | `isengard-*.x86_64.rpm` (or `*.aarch64.rpm`) |
| Any (Arch, Void, manual) | `isengard-*-linux-*.tar.gz` |

```sh
# Debian/Ubuntu
sudo apt install ./isengard_*_amd64.deb

# Fedora
sudo dnf install ./isengard-*.x86_64.rpm

# Tarball
tar -xzf isengard-*-linux-*.tar.gz
sudo install -m755 isengard-*/bin/isengard /usr/local/bin/isengard
# …copy .desktop + icon from share/ (see README.txt inside the archive)
```

App id / Wayland window class: `app.isengard.edtir` (icons and `.desktop` are
included in the packages).

Verify downloads with `SHA256SUMS` on the release.

## Install (macOS)

Isengard is not notarized by Apple (that needs a paid developer account), so
macOS treats a browser download as untrusted. Pick one:

**Terminal (no warnings):**

```sh
curl -fsSL https://raw.githubusercontent.com/rathpanha/isengard/master/scripts/install-macos.sh | bash
```

Files downloaded by `curl` are not quarantined, so Isengard opens normally.

**Disk image:** download `isengard-*-macos-universal.dmg`, drag Isengard to
Applications, then open **System Settings → Privacy & Security** and click
**Open Anyway** (or run `xattr -dr com.apple.quarantine /Applications/Isengard.app`).

Once installed, **Check for Updates…** updates Isengard in place with no
prompts. The first time the Claude Agent reads your Claude Code login, macOS
asks for Keychain access once — choose **Always Allow**.

## Install (Windows)

Isengard is not code-signed (that needs a paid certificate), so a zip downloaded
in a browser shows SmartScreen's "Windows protected your PC" (**More info → Run
anyway**). To avoid it, install from PowerShell:

```powershell
irm https://raw.githubusercontent.com/rathpanha/isengard/master/scripts/install-windows.ps1 | iex
```

It installs to `%LOCALAPPDATA%\Programs\Isengard` (no administrator rights),
adds a Start Menu shortcut, and puts the folder on your `PATH`. **Check for
Updates…** then updates Isengard in place. Only 64-bit Intel/AMD Windows is
built.

### After install

- **Bun** may need a one-time Install from the first-run dialog (or use a Bun
  already on `PATH` / `~/.bun/bin`).
- **Language servers** are not inside the package. Use the status-bar LSP menu
  → **Install** (downloads under the app data dir — e.g. Linux
  `~/.local/share/isengard/lsp/`, macOS
  `~/Library/Application Support/isengard/lsp/` — never into your system
  toolchain).
- **The agent** is optional: Install / Login from the Agent panel. No API key
  is stored in Isengard — you sign in with Claude Code’s own flow.

## Build from source

See [docs/architecture.md](docs/architecture.md) (Rust via rustup, Linux
system packages, `cargo run` / `cargo build --release`).

Package on Linux after a release build:

```sh
cargo build --release
./scripts/package-linux.sh   # needs `nfpm` on PATH → writes dist/linux/
```

Package on macOS (`.app`, `.dmg`, `.tar.gz` → `dist/macos/`):

```sh
./scripts/package-macos.sh   # universal; TARGETS=aarch64-apple-darwin for one arch
```

## License

**GPL-3.0-only** — [LICENSE](LICENSE). Third-party credits:
[docs/credits.md](docs/credits.md).

Forks and private copies are fine. **Pull requests are not accepted** —
[CONTRIBUTING.md](CONTRIBUTING.md).

## Report a bug

Found a problem? [Open an issue](https://github.com/rathpanha/isengard/issues/new/choose)
and fill in the template. Isengard is maintained best-effort, so an issue
**may not get picked up or fixed**.

## Architecture

Rust desktop app on **GPUI Kit** (Zed’s GPUI). The binary is the editor shell;
**Bun**, language servers, and the Claude Agent adapter install on
demand into the app data folder and run as separate processes (LSP / ACP /
PTY). No Tokio — threads + `flume`. Full stack, process map, on-disk layout,
and `src/` map: [docs/architecture.md](docs/architecture.md).

## Docs

| Doc | What |
| --- | --- |
| [docs/architecture.md](docs/architecture.md) | Stack, process map, bootstrap, `src/` map |
| [docs/status.md](docs/status.md) | What works / deferred |
| [docs/design.md](docs/design.md) | UI rules |
| [docs/credits.md](docs/credits.md) | Third-party recognition |
| [docs/changelog.md](docs/changelog.md) | History |
