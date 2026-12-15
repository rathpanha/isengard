# Credits & recognition

Isengard stands on other people's work. This page names the projects and
people we rely on. Full legal text lives next to each asset or in the
dependency's crate; this is recognition, not a substitute for those licenses.

Isengard itself is **GPL-3.0-only** — see [LICENSE](../LICENSE) and
[CONTRIBUTING.md](../CONTRIBUTING.md).

## UI framework & components

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| [GPUI Kit](https://gpui-kit.com) (`gpui-kit` / `gpui-component`) | [Longbridge](https://github.com/longbridge/gpui-kit) | Apache-2.0 | Desktop UI components (Tree, Editor, Dialog, menus, …) |
| [GPUI](https://gpui.rs) (`gpui-pre`) | [Zed Industries](https://zed.dev) (Nathan Sobo and contributors) | Apache-2.0 | GPU UI runtime under GPUI Kit |

Lucide icons ship with GPUI Kit's default assets ([Lucide](https://lucide.dev))
and power most of our chrome (buttons, menus, etc.).

## Syntax highlighting

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| Tree-sitter grammars (via GPUI Kit `tree-sitter-languages`) | Tree-sitter community / grammar authors | various (per grammar) | Language parsing and highlight scopes in the editor |
| [Ayu Darker](https://github.com/k4yt3x/zed-theme-ayu-darker) (Zed theme) | [k4yt3x](https://github.com/k4yt3x) | GPL-3.0 | Editor token colours (`assets/themes/`) |
| [Ayu](https://github.com/dempfi/ayu) | [Ike Ku](https://github.com/dempfi) | (original palette) | Palette Ayu Darker builds on |
| GraphQL highlight query | Adapted from [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter) / [Helix](https://github.com/helix-editor/helix) queries for [joowani/tree-sitter-graphql](https://github.com/joowani/tree-sitter-graphql) | as upstream | `assets/highlights/graphql.scm` (Kit ships an empty GraphQL query) |
| TSX JSX highlight query | Adapted from [Helix](https://github.com/helix-editor/helix) `_jsx` queries | as upstream | `assets/highlights/tsx_jsx.scm` (appended to Kit TypeScript highlights; Kit ships only a TS delta for TSX) |

Theme notice: [`assets/themes/NOTICE.txt`](../assets/themes/NOTICE.txt).

## Fonts

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) | JetBrains / The JetBrains Mono Project Authors | SIL OFL 1.1 | Base UI + editor typeface |
| [Nerd Fonts](https://github.com/ryanoasis/nerd-fonts) | [Ryan L McIntyre](https://github.com/ryanoasis) and contributors | OFL (fonts) / MIT (patcher) | Glyphs patched into our JetBrains Mono Nerd Font files |

License files: [`assets/fonts/OFL.txt`](../assets/fonts/OFL.txt),
[`assets/fonts/LICENSE-NerdFonts.txt`](../assets/fonts/LICENSE-NerdFonts.txt).

## Icons (file tree)

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) | [Material Extensions](https://github.com/material-extensions) | MIT | File/folder SVGs + `material-icons.json` associations |

License: [`assets/icons/material/LICENSE`](../assets/icons/material/LICENSE).

## Sounds

- `assets/sounds/agent-done.wav` — "Long pop" (mixkit-long-pop-2358) from
  [Mixkit](https://mixkit.co/free-sound-effects/), used under the
  [Mixkit Sound Effects Free License](https://mixkit.co/license/#sfxFree).

- `assets/sounds/command-failed.wav` — supplied by the project owner (converted
  from their `faaah.mp3`); played when a terminal or agent command fails.

## Screen capture

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| [xcap](https://github.com/nashaofu/xcap) | [nashaofu](https://github.com/nashaofu) | Apache-2.0 | Display / window capture for the screenshot tool (macOS, Windows) |
| [ashpd](https://github.com/bilelmoussaoui/ashpd) | [Bilal Elmoussaoui](https://github.com/bilelmoussaoui) | MIT | xdg-desktop-portal Screenshot dialog for the screenshot tool (Linux) |
| [tray-icon](https://github.com/tauri-apps/tray-icon) | [Tauri](https://github.com/tauri-apps) | MIT / Apache-2.0 | System tray icon and menu (macOS, Windows) |
| [ksni](https://github.com/iovxw/ksni) | [iovxw](https://github.com/iovxw) | Apache-2.0 | System tray icon and menu over D-Bus (Linux) |
| [arboard](https://github.com/1Password/arboard) | [1Password](https://github.com/1Password) | MIT / Apache-2.0 | Clipboard image read for the Windows region screenshot |

## JS runtime (not linked into the binary)

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| [Bun](https://bun.com) (pinned 1.4.5) | Oven | MIT (runtime; see bun.com) | App-local install; `bun add` for agent + npm-packaged LSPs; run those CLIs; `bun fmt` for web/markup format-on-save |

## AI agents

| Project | Who | License | How we use it |
| --- | --- | --- | --- |
| [Agent Client Protocol](https://agentclientprotocol.com) (`agent-client-protocol` crate) | [agentclientprotocol](https://github.com/agentclientprotocol/rust-sdk) (created by Zed Industries) | Apache-2.0 | Protocol types + client connection for the Agent panel |
| [`@agentclientprotocol/claude-agent-acp`](https://github.com/agentclientprotocol/claude-agent-acp) | agentclientprotocol | Apache-2.0 | Built-in Claude Agent; installed app-locally on demand, run as a subprocess (not bundled) |

## Rust crates (direct)

These are the crates we declare in `Cargo.toml` (transitive crates are too
many to list; `cargo tree` is the full graph).

| Crate | Role |
| --- | --- |
| `gpui-kit` | UI (see above) |
| `anyhow` | Error context |
| `serde` / `serde_json` | Config and workspace JSON |
| `dirs` | Config directory path |
| `log` / `env_logger` | Logging |
| `rust-embed` | Bundled assets |
| `ignore` | `.gitignore` matching (tree dim + project search walk) |
| `regex` / `aho-corasick` | Project Find & Replace matcher + literal prefilter |
| `similar` | Line diff for Source Control side-by-side highlights |
| `lsp-types` | LSP JSON types (match GPUI Kit); IntelliSense client |
| `url` | `file://` URIs for language-server documents |
| `alacritty_terminal` | VTE / terminal grid state for the integrated panel |
| `portable-pty` | PTY + default shell spawn (wezterm) |
| `libc` | Signal the terminal's foreground process group on quit (Unix) |
| `notify` | Cross-platform file watching (reload tabs, refresh tree / Git) |
| `open` | Open terminal URLs in the system browser |
| `sha2` / `minisign-verify` | Update downloads: SHA-256 check + minisign signature on `SHA256SUMS` |
| `trash` | Move tree Delete to the OS Trash / Recycle Bin |
| `parking_lot` / `flume` / `ropey` | Sync + channels for the adapted terminal view (flume also bridges the agent thread) |
| `agent-client-protocol` | Agent panel ACP client (see AI agents above) |
| `base64` | Encode pasted images for ACP `image` prompt blocks |
| `futures` | `block_on` executor for the agent connection thread |
| `cc` | Build pin for tree-sitter/SQL + Windows resource embed |
| `embed-resource` | Windows `.exe` icon (build) |
| `objc2` / `objc2-app-kit` / `objc2-foundation` | macOS Dock icon at runtime |
| `objc2-user-notifications` / `block2` | macOS native agent-done notifications (app bundle) |
| `image` | Decode PNG for `WindowOptions::icon` (X11); re-encode ICO/BMP/TIFF → PNG for ACP agent image blocks |
| `ureq` / `flate2` / `tar` / `zip` / `xz2` | App-local LSP / Bun / update downloads and archive extract (`xz2` static on macOS) |
| `chrono` | Local timezone for Claude plan-usage reset tooltips |
| `tempfile` | Tests only |

Packaging metadata targets [cargo-bundle](https://github.com/burtonageo/cargo-bundle)
for macOS `.app` / Linux `.deb` builds (dev tool, not a runtime dependency).

## Inspiration (not copied)

Workspace UX (multi-root folders, preview tabs, session restore) and the
bottom integrated terminal follow patterns familiar from **Visual Studio Code**
and other editors. That is behavioural inspiration, not copied source.

The terminal view under `src/terminal/` is adapted from
[gpui-terminal](https://github.com/zortax/gpui-terminal) (MIT/Apache-2.0) for
our GPUI Kit / `gpui-pre` 0.3.8 pin — the crates.io crate targets a different
GPUI and is not a direct dependency.

## Keeping this page honest

When you add a bundled asset, vendored query, or notable direct dependency,
add a row here in the same change and keep the license file next to the asset.
See [README.md](README.md) (agent protocol).
