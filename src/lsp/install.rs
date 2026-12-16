//! App-local language-server install / uninstall.
//!
//! Downloads land under `dirs::data_dir()/isengard/lsp/` (bin + pkg). Resolve
//! prefers that tree, then falls back to the system `PATH`. Install never runs
//! global package-manager commands (`npm -g`, `pip`, `brew`, …).

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use tar::Archive;

/// How to fetch a language server into the app data dir.
#[derive(Debug, Clone, Copy)]
pub enum FetchKind {
    /// GitHub / release asset for this host.
    Binary { select: fn() -> Option<BinaryAsset> },
    /// `GOBIN=<lsp/bin> go install <module>@<version>` (app-local only).
    GoInstall {
        module: &'static str,
        version: &'static str,
    },
    /// Eclipse JDT LS tarball into `pkg/jdtls` plus an Isengard launcher
    /// (needs a user-installed JDK 21+ at run time, not at install time).
    Jdtls,
    /// `bun add --cwd <lsp/pkg/…>` (needs Bun, see `runtime`; never global).
    Npm { packages: &'static [NpmSpec] },
}

#[derive(Debug, Clone, Copy)]
pub struct NpmSpec {
    pub name: &'static str,
    pub version: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub enum AssetFormat {
    /// `.gz` wrapping a single binary (no tar).
    GzipFile,
    /// Uncompressed executable bytes.
    RawBinary,
    TarGz,
    TarXz,
    Zip,
}

/// One host-specific download.
#[derive(Debug, Clone, Copy)]
pub struct BinaryAsset {
    pub url: &'static str,
    pub format: AssetFormat,
    /// Path of the executable inside the archive (empty for single-file formats).
    pub member: &'static str,
    /// Keep the full extract under `pkg/<id>/` and wrap `bin/` (needed when the
    /// binary loads sibling files, e.g. lua-language-server).
    pub keep_tree: bool,
}

/// One-click install recipe shown in dialogs / status-bar catalog.
#[derive(Debug, Clone, Copy)]
pub struct InstallRecipe {
    /// Short name shown in dialogs.
    pub name: &'static str,
    /// One-line explanation.
    pub summary: &'static str,
    /// Subdirectory under `lsp/pkg/` (and uninstall key).
    pub pkg_id: &'static str,
    /// Names written into `lsp/bin/` (may be several for one npm package).
    pub bin_names: &'static [&'static str],
    pub fetch: FetchKind,
}

impl InstallRecipe {
    /// Dialog line describing what Install will do.
    pub fn install_hint(&self) -> String {
        match self.fetch {
            FetchKind::Binary { .. } => {
                format!(
                    "Download {0} into Isengard’s data folder (not your system PATH).",
                    self.name
                )
            }
            FetchKind::Jdtls => format!(
                "Download Eclipse JDT LS {JDTLS_VERSION} into Isengard’s data folder. \
                 Running it needs a JDK 21+ on this machine."
            ),
            FetchKind::GoInstall { module, version } => {
                format!("Run `go install {module}@{version}` with GOBIN set to Isengard’s lsp/bin.")
            }
            FetchKind::Npm { packages } => {
                let list: Vec<_> = packages
                    .iter()
                    .map(|p| format!("{}@{}", p.name, p.version))
                    .collect();
                format!(
                    "Run `bun add --cwd …/isengard/lsp/pkg/{}` ({}) — not global.",
                    self.pkg_id,
                    list.join(", ")
                )
            }
        }
    }
}

/// Root: `…/isengard/lsp`.
pub fn lsp_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("isengard")
        .join("lsp")
}

pub fn bin_dir(root: &Path) -> PathBuf {
    root.join("bin")
}

pub fn pkg_dir(root: &Path, pkg_id: &str) -> PathBuf {
    root.join("pkg").join(pkg_id)
}

fn command_basename(command: &str) -> &str {
    Path::new(command)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(command)
}

fn bin_candidate(root: &Path, basename: &str) -> PathBuf {
    let dir = bin_dir(root);
    #[cfg(windows)]
    {
        let exe = dir.join(format!("{basename}.exe"));
        if exe.is_file() {
            return exe;
        }
        let cmd = dir.join(format!("{basename}.cmd"));
        if cmd.is_file() {
            return cmd;
        }
    }
    dir.join(basename)
}

/// `true` when Isengard has an app-local binary/wrapper for this command.
pub fn is_app_local(command: &str) -> bool {
    is_app_local_in(command, &lsp_root())
}

pub fn is_app_local_in(command: &str, root: &Path) -> bool {
    let path = Path::new(command);
    if path.is_absolute() || command.contains('/') || command.contains('\\') {
        return false;
    }
    bin_candidate(root, command_basename(command)).is_file()
}

/// Resolve executable: absolute path as-is → app-local bin → system `PATH`.
pub fn resolve_command(command: &str) -> Option<PathBuf> {
    resolve_command_in(command, &lsp_root())
}

pub fn resolve_command_in(command: &str, root: &Path) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() || command.contains('/') || command.contains('\\') {
        return path.is_file().then(|| path.to_path_buf());
    }
    let local = bin_candidate(root, command_basename(command));
    if local.is_file() {
        return Some(local);
    }
    find_on_path(command)
}

fn find_on_path(command: &str) -> Option<PathBuf> {
    let path_os = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_os) {
        let candidate = dir.join(command);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{command}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

/// Known install recipe for this server binary (basename of `command`).
pub fn recipe_for_command(command: &str) -> Option<InstallRecipe> {
    let name = command_basename(command);

    Some(match name {
        "bun" => InstallRecipe {
            name: "Bun",
            summary: "JavaScript runtime for the agent, formatter and Node-based servers.",
            pkg_id: "bun",
            bin_names: &["bun"],
            fetch: FetchKind::Binary { select: bun_asset },
        },
        "rust-analyzer" => InstallRecipe {
            name: "rust-analyzer",
            summary: "Rust IntelliSense (completion, hover, go-to-definition).",
            pkg_id: "rust-analyzer",
            bin_names: &["rust-analyzer"],
            fetch: FetchKind::Binary {
                select: rust_analyzer_asset,
            },
        },
        "gopls" => InstallRecipe {
            name: "gopls",
            summary: "Go language server.",
            pkg_id: "gopls",
            bin_names: &["gopls"],
            fetch: FetchKind::GoInstall {
                module: "golang.org/x/tools/gopls",
                version: "v0.20.0",
            },
        },
        "typescript-language-server" => InstallRecipe {
            name: "typescript-language-server",
            summary: "JavaScript / TypeScript language server.",
            pkg_id: "typescript-language-server",
            bin_names: &["typescript-language-server"],
            fetch: FetchKind::Npm {
                packages: &[
                    NpmSpec {
                        name: "typescript",
                        version: "5.7.3",
                    },
                    NpmSpec {
                        name: "typescript-language-server",
                        version: "4.3.3",
                    },
                ],
            },
        },
        "pyright-langserver" | "pyright" => InstallRecipe {
            name: "pyright",
            summary: "Python language server (Pyright).",
            pkg_id: "pyright",
            bin_names: &["pyright-langserver", "pyright"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "pyright",
                    version: "1.1.391",
                }],
            },
        },
        "vscode-json-language-server"
        | "vscode-css-language-server"
        | "vscode-html-language-server" => InstallRecipe {
            name: "vscode-langservers-extracted",
            summary: "JSON / CSS / HTML language servers.",
            pkg_id: "vscode-langservers-extracted",
            bin_names: &[
                "vscode-json-language-server",
                "vscode-css-language-server",
                "vscode-html-language-server",
            ],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "vscode-langservers-extracted",
                    version: "4.10.0",
                }],
            },
        },
        "yaml-language-server" => InstallRecipe {
            name: "yaml-language-server",
            summary: "YAML language server.",
            pkg_id: "yaml-language-server",
            bin_names: &["yaml-language-server"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "yaml-language-server",
                    version: "1.15.0",
                }],
            },
        },
        "bash-language-server" => InstallRecipe {
            name: "bash-language-server",
            summary: "Bash language server.",
            pkg_id: "bash-language-server",
            bin_names: &["bash-language-server"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "bash-language-server",
                    version: "5.4.0",
                }],
            },
        },
        "dockerfile-language-server-nodejs" | "docker-langserver" => InstallRecipe {
            name: "dockerfile-language-server",
            summary: "Dockerfile language server.",
            pkg_id: "dockerfile-language-server",
            bin_names: &["docker-langserver"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "dockerfile-language-server-nodejs",
                    version: "0.13.0",
                }],
            },
        },
        "svelteserver" => InstallRecipe {
            name: "svelte-language-server",
            summary: "Svelte language server.",
            pkg_id: "svelte-language-server",
            bin_names: &["svelteserver"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "svelte-language-server",
                    version: "0.17.10",
                }],
            },
        },
        "vue-language-server" => InstallRecipe {
            name: "vue-language-server",
            summary: "Vue language server (Volar).",
            pkg_id: "vue-language-server",
            bin_names: &["vue-language-server"],
            fetch: FetchKind::Npm {
                packages: &[
                    NpmSpec {
                        name: "typescript",
                        version: "5.7.3",
                    },
                    NpmSpec {
                        name: "@vue/language-server",
                        version: "3.3.14",
                    },
                ],
            },
        },
        "ngserver" => InstallRecipe {
            name: "angular-language-server",
            summary: "Angular language server.",
            pkg_id: "angular-language-server",
            bin_names: &["ngserver"],
            fetch: FetchKind::Npm {
                packages: &[
                    NpmSpec {
                        name: "typescript",
                        version: "5.7.3",
                    },
                    NpmSpec {
                        name: "@angular/language-service",
                        version: "19.2.0",
                    },
                    NpmSpec {
                        name: "@angular/language-server",
                        version: "19.2.0",
                    },
                ],
            },
        },
        "prisma-language-server" => InstallRecipe {
            name: "prisma-language-server",
            summary: "Prisma language server.",
            pkg_id: "prisma-language-server",
            bin_names: &["prisma-language-server"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "@prisma/language-server",
                    version: "31.13.0",
                }],
            },
        },
        "elm-language-server" => InstallRecipe {
            name: "elm-language-server",
            summary: "Elm language server.",
            pkg_id: "elm-language-server",
            bin_names: &["elm-language-server"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "@elm-tooling/elm-language-server",
                    version: "2.8.0",
                }],
            },
        },
        "purescript-language-server" => InstallRecipe {
            name: "purescript-language-server",
            summary: "PureScript language server.",
            pkg_id: "purescript-language-server",
            bin_names: &["purescript-language-server"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "purescript-language-server",
                    version: "0.18.5",
                }],
            },
        },
        "nomicfoundation-solidity-language-server" => InstallRecipe {
            name: "solidity-language-server",
            summary: "Solidity language server.",
            pkg_id: "solidity-language-server",
            bin_names: &["nomicfoundation-solidity-language-server"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "@nomicfoundation/solidity-language-server",
                    version: "0.9.3",
                }],
            },
        },
        "intelephense" => InstallRecipe {
            name: "intelephense",
            summary: "PHP language server.",
            pkg_id: "intelephense",
            bin_names: &["intelephense"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "intelephense",
                    version: "1.18.5",
                }],
            },
        },
        "perlnavigator" => InstallRecipe {
            name: "perlnavigator",
            summary: "Perl language server.",
            pkg_id: "perlnavigator",
            bin_names: &["perlnavigator"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "perlnavigator-server",
                    version: "0.8.12",
                }],
            },
        },
        "astro-ls" => InstallRecipe {
            name: "astro-ls",
            summary: "Astro language server.",
            pkg_id: "astro-language-server",
            bin_names: &["astro-ls"],
            fetch: FetchKind::Npm {
                packages: &[NpmSpec {
                    name: "@astrojs/language-server",
                    version: "2.15.4",
                }],
            },
        },
        "taplo" => InstallRecipe {
            name: "taplo",
            summary: "TOML language server.",
            pkg_id: "taplo",
            bin_names: &["taplo"],
            fetch: FetchKind::Binary {
                select: taplo_asset,
            },
        },
        "marksman" => InstallRecipe {
            name: "marksman",
            summary: "Markdown language server.",
            pkg_id: "marksman",
            bin_names: &["marksman"],
            fetch: FetchKind::Binary {
                select: marksman_asset,
            },
        },
        "zls" => InstallRecipe {
            name: "zls",
            summary: "Zig language server.",
            pkg_id: "zls",
            bin_names: &["zls"],
            fetch: FetchKind::Binary { select: zls_asset },
        },
        "jdtls" => InstallRecipe {
            name: "jdtls",
            summary: "Java language server (needs JDK 21+).",
            pkg_id: "jdtls",
            bin_names: &["jdtls"],
            fetch: FetchKind::Jdtls,
        },
        "lua-language-server" => InstallRecipe {
            name: "lua-language-server",
            summary: "Lua language server.",
            pkg_id: "lua-language-server",
            bin_names: &["lua-language-server"],
            fetch: FetchKind::Binary {
                select: lua_ls_asset,
            },
        },
        _ => return None,
    })
}

fn host_os_arch() -> Option<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "windows",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => return None,
    };
    Some((os, arch))
}

fn bun_asset() -> Option<BinaryAsset> {
    // Pinned release: https://github.com/oven-sh/bun/releases/tag/bun-v1.4.5
    const TAG: &str = "bun-v1.4.5";
    let (os, arch) = host_os_arch()?;
    let arch = if arch == "x86_64" { "x64" } else { arch };
    Some(BinaryAsset {
        url: leak_url(format!(
            "https://github.com/oven-sh/bun/releases/download/{TAG}/bun-{os}-{arch}.zip"
        )),
        format: AssetFormat::Zip,
        member: if os == "windows" { "bun.exe" } else { "bun" },
        keep_tree: false,
    })
}

fn rust_analyzer_asset() -> Option<BinaryAsset> {
    // Pinned release: https://github.com/rust-lang/rust-analyzer/releases/tag/2025-12-22
    const TAG: &str = "2025-12-22";
    let (os, arch) = host_os_arch()?;
    let (file, format) = match (os, arch) {
        ("darwin", "aarch64") => (
            "rust-analyzer-aarch64-apple-darwin.gz",
            AssetFormat::GzipFile,
        ),
        ("darwin", "x86_64") => (
            "rust-analyzer-x86_64-apple-darwin.gz",
            AssetFormat::GzipFile,
        ),
        ("linux", "aarch64") => (
            "rust-analyzer-aarch64-unknown-linux-gnu.gz",
            AssetFormat::GzipFile,
        ),
        ("linux", "x86_64") => (
            "rust-analyzer-x86_64-unknown-linux-gnu.gz",
            AssetFormat::GzipFile,
        ),
        ("windows", "aarch64") => (
            "rust-analyzer-aarch64-pc-windows-msvc.zip",
            AssetFormat::Zip,
        ),
        ("windows", "x86_64") => ("rust-analyzer-x86_64-pc-windows-msvc.zip", AssetFormat::Zip),
        _ => return None,
    };
    let member = if matches!(format, AssetFormat::Zip) {
        "rust-analyzer.exe"
    } else {
        ""
    };
    Some(BinaryAsset {
        url: leak_url(format!(
            "https://github.com/rust-lang/rust-analyzer/releases/download/{TAG}/{file}"
        )),
        format,
        member,
        keep_tree: false,
    })
}

fn taplo_asset() -> Option<BinaryAsset> {
    const TAG: &str = "0.10.0";
    let (os, arch) = host_os_arch()?;
    let file = match (os, arch) {
        ("darwin", "aarch64") => "taplo-darwin-aarch64.gz",
        ("darwin", "x86_64") => "taplo-darwin-x86_64.gz",
        ("linux", "aarch64") => "taplo-linux-aarch64.gz",
        ("linux", "x86_64") => "taplo-linux-x86_64.gz",
        ("windows", "aarch64") => "taplo-windows-aarch64.zip",
        ("windows", "x86_64") => "taplo-windows-x86_64.zip",
        _ => return None,
    };
    let format = if file.ends_with(".zip") {
        AssetFormat::Zip
    } else {
        AssetFormat::GzipFile
    };
    let member = if matches!(format, AssetFormat::Zip) {
        "taplo.exe"
    } else {
        ""
    };
    Some(BinaryAsset {
        url: leak_url(format!(
            "https://github.com/tamasfe/taplo/releases/download/{TAG}/{file}"
        )),
        format,
        member,
        keep_tree: false,
    })
}

fn marksman_asset() -> Option<BinaryAsset> {
    const TAG: &str = "2026-02-08";
    let (os, arch) = host_os_arch()?;
    let file = match (os, arch) {
        ("darwin", _) => "marksman-macos",
        ("linux", "aarch64") => "marksman-linux-arm64",
        ("linux", "x86_64") => "marksman-linux-x64",
        ("windows", _) => "marksman.exe",
        _ => return None,
    };
    Some(BinaryAsset {
        url: leak_url(format!(
            "https://github.com/artempyanykh/marksman/releases/download/{TAG}/{file}"
        )),
        format: AssetFormat::RawBinary,
        member: "",
        keep_tree: false,
    })
}

fn zls_asset() -> Option<BinaryAsset> {
    const TAG: &str = "0.16.0";
    let (os, arch) = host_os_arch()?;
    let (file, format, member) = match (os, arch) {
        ("darwin", "aarch64") => ("zls-aarch64-macos.tar.xz", AssetFormat::TarXz, "zls"),
        ("darwin", "x86_64") => ("zls-x86_64-macos.tar.xz", AssetFormat::TarXz, "zls"),
        ("linux", "aarch64") => ("zls-aarch64-linux.tar.xz", AssetFormat::TarXz, "zls"),
        ("linux", "x86_64") => ("zls-x86_64-linux.tar.xz", AssetFormat::TarXz, "zls"),
        ("windows", "aarch64") => ("zls-aarch64-windows.zip", AssetFormat::Zip, "zls.exe"),
        ("windows", "x86_64") => ("zls-x86_64-windows.zip", AssetFormat::Zip, "zls.exe"),
        _ => return None,
    };
    Some(BinaryAsset {
        url: leak_url(format!(
            "https://github.com/zigtools/zls/releases/download/{TAG}/{file}"
        )),
        format,
        member,
        keep_tree: false,
    })
}

fn lua_ls_asset() -> Option<BinaryAsset> {
    const VER: &str = "3.19.2";
    let (os, arch) = host_os_arch()?;
    let (file, format, member) = match (os, arch) {
        ("darwin", "aarch64") => (
            "lua-language-server-3.19.2-darwin-arm64.tar.gz",
            AssetFormat::TarGz,
            "bin/lua-language-server",
        ),
        ("darwin", "x86_64") => (
            "lua-language-server-3.19.2-darwin-x64.tar.gz",
            AssetFormat::TarGz,
            "bin/lua-language-server",
        ),
        ("linux", "aarch64") => (
            "lua-language-server-3.19.2-linux-arm64.tar.gz",
            AssetFormat::TarGz,
            "bin/lua-language-server",
        ),
        ("linux", "x86_64") => (
            "lua-language-server-3.19.2-linux-x64.tar.gz",
            AssetFormat::TarGz,
            "bin/lua-language-server",
        ),
        ("windows", "x86_64") => (
            "lua-language-server-3.19.2-win32-x64.zip",
            AssetFormat::Zip,
            "bin/lua-language-server.exe",
        ),
        _ => return None,
    };
    Some(BinaryAsset {
        url: leak_url(format!(
            "https://github.com/LuaLS/lua-language-server/releases/download/{VER}/{file}"
        )),
        format,
        member,
        keep_tree: true,
    })
}

/// Leak a URL string for `'static` recipe tables (install is rare; OK).
fn leak_url(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Whether the language-server binary looks usable (app-local or PATH).
pub fn is_server_ready(command: &str) -> bool {
    let Some(path) = resolve_command(command) else {
        return false;
    };
    let name = command_basename(command);
    // rustup ships a PATH shim that exists before `rustup component add`.
    // App-local downloads are real binaries — skip the shim check for those.
    if name == "rust-analyzer" && !is_app_local(command) {
        return crate::process::command(&path)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    true
}

/// Download / install [`InstallRecipe`] into the app data dir.
pub fn run_install(recipe: &InstallRecipe) -> Result<(), String> {
    run_install_in(recipe, &lsp_root())
}

pub fn run_install_in(recipe: &InstallRecipe, root: &Path) -> Result<(), String> {
    fs::create_dir_all(bin_dir(root)).map_err(|e| e.to_string())?;
    match recipe.fetch {
        FetchKind::Binary { select } => {
            let asset = select()
                .ok_or_else(|| format!("No download asset for {} on this OS/arch", recipe.name))?;
            install_binary(recipe, &asset, root)
        }
        FetchKind::Jdtls => install_jdtls(recipe, root),
        FetchKind::GoInstall { module, version } => install_go(module, version, root),
        FetchKind::Npm { packages } => install_npm(recipe, packages, root),
    }
}

fn install_binary(recipe: &InstallRecipe, asset: &BinaryAsset, root: &Path) -> Result<(), String> {
    let bytes = download(asset.url)?;
    let staging = root.join("tmp").join(recipe.pkg_id);
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    match asset.format {
        AssetFormat::GzipFile => {
            let dest = if asset.keep_tree {
                staging.join(recipe.bin_names[0])
            } else {
                bin_path(root, recipe.bin_names[0])
            };
            write_gzip_file(&bytes, &dest)?;
            set_executable(&dest)?;
            if asset.keep_tree {
                write_wrapper(root, recipe.bin_names[0], &dest)?;
            }
        }
        AssetFormat::RawBinary => {
            let dest = bin_path(root, recipe.bin_names[0]);
            fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
            set_executable(&dest)?;
        }
        AssetFormat::TarGz => {
            let dec = GzDecoder::new(bytes.as_slice());
            Archive::new(dec)
                .unpack(&staging)
                .map_err(|e| format!("tar.gz extract: {e}"))?;
            finish_extracted(recipe, asset, root, &staging)?;
        }
        AssetFormat::TarXz => {
            let dec = xz2::read::XzDecoder::new(bytes.as_slice());
            Archive::new(dec)
                .unpack(&staging)
                .map_err(|e| format!("tar.xz extract: {e}"))?;
            finish_extracted(recipe, asset, root, &staging)?;
        }
        AssetFormat::Zip => {
            extract_zip(&bytes, &staging)?;
            finish_extracted(recipe, asset, root, &staging)?;
        }
    }

    let _ = fs::remove_dir_all(root.join("tmp").join(recipe.pkg_id));
    Ok(())
}

fn finish_extracted(
    recipe: &InstallRecipe,
    asset: &BinaryAsset,
    root: &Path,
    staging: &Path,
) -> Result<(), String> {
    let member = if asset.member.is_empty() {
        recipe.bin_names[0]
    } else {
        asset.member
    };
    let found =
        find_member(staging, member).ok_or_else(|| format!("archive missing `{member}`"))?;

    if asset.keep_tree {
        let pkg = pkg_dir(root, recipe.pkg_id);
        let _ = fs::remove_dir_all(&pkg);
        fs::create_dir_all(pkg.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
        // Move staging → pkg (contents may already be at staging root).
        rename_or_copy_dir(staging, &pkg)?;
        let target = pkg.join(member);
        if !target.is_file() {
            // Some archives nest an extra top folder.
            let target = find_member(
                &pkg,
                Path::new(member)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(member),
            )
            .ok_or_else(|| format!("extracted tree missing `{member}`"))?;
            set_executable(&target)?;
            write_wrapper(root, recipe.bin_names[0], &target)?;
        } else {
            set_executable(&target)?;
            write_wrapper(root, recipe.bin_names[0], &target)?;
        }
    } else {
        let dest = bin_path(root, recipe.bin_names[0]);
        fs::copy(&found, &dest).map_err(|e| e.to_string())?;
        set_executable(&dest)?;
        let _ = fs::remove_dir_all(staging);
    }
    Ok(())
}

/// Newest milestone that still runs on JDK 21 (1.63.0 requires JavaSE 25).
const JDTLS_VERSION: &str = "1.57.0";
const JDTLS_BUILD: &str = "202602261110";

/// jdtls ships one `config_*` folder per platform.
fn jdtls_config_dir() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => "config_win",
        ("macos", "aarch64") => "config_mac_arm",
        ("macos", _) => "config_mac",
        (_, "aarch64") => "config_linux_arm",
        _ => "config_linux",
    }
}

/// Lombok agent jar the launcher can load (`ISENGARD_JDTLS_LOMBOK`). Without
/// it jdtls does not see Lombok-generated members and reports false errors.
const LOMBOK_VERSION: &str = "1.18.48";

/// `…/lsp/pkg/jdtls/lombok.jar` — fetched by the jdtls Install (or on demand).
pub fn lombok_jar_path(root: &Path) -> PathBuf {
    pkg_dir(root, "jdtls").join("lombok.jar")
}

/// Download the pinned Lombok jar next to jdtls (`jdtls` need not be installed).
pub fn install_lombok(root: &Path) -> Result<(), String> {
    let bytes = download(&format!(
        "https://repo1.maven.org/maven2/org/projectlombok/lombok/{LOMBOK_VERSION}/\
         lombok-{LOMBOK_VERSION}.jar"
    ))?;
    let dest = lombok_jar_path(root);
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = dest.with_extension("part");
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &dest).map_err(|e| e.to_string())
}

/// Rewrite the installed `jdtls` launcher when this build's script differs
/// (a launcher from an older version lacks newer env switches). No-op while
/// jdtls is not installed app-locally.
pub fn refresh_jdtls_launcher() -> io::Result<()> {
    let root = lsp_root();
    let pkg = pkg_dir(&root, "jdtls");
    if !pkg.join("plugins").is_dir() {
        return Ok(());
    }
    let windows = cfg!(windows);
    let script = jdtls_launcher(&pkg, jdtls_config_dir(), windows);
    let dest = bin_dir(&root).join(if windows { "jdtls.cmd" } else { "jdtls" });
    if fs::read_to_string(&dest).is_ok_and(|current| current == script) {
        return Ok(());
    }
    fs::create_dir_all(bin_dir(&root))?;
    fs::write(&dest, script)?;
    set_executable(&dest).map_err(io::Error::other)
}

/// `jdtls` launcher. Env: `ISENGARD_JAVA` (java binary), `ISENGARD_JDTLS_DATA`
/// (workspace index dir), `ISENGARD_JDTLS_XMX` (heap cap, default 1g),
/// `ISENGARD_JDTLS_LOMBOK` (Lombok jar, loaded as a `-javaagent`).
fn jdtls_launcher(pkg: &Path, config: &str, windows: bool) -> String {
    let pkg = pkg.display();
    const JVM: &str = "-Declipse.application=org.eclipse.jdt.ls.core.id1 \
-Dosgi.bundles.defaultStartLevel=4 -Declipse.product=org.eclipse.jdt.ls.core.product \
-XX:+UseG1GC -XX:+UseStringDeduplication --add-modules=ALL-SYSTEM \
--add-opens java.base/java.util=ALL-UNNAMED --add-opens java.base/java.lang=ALL-UNNAMED";
    if windows {
        let jvm = JVM;
        format!(
            "@echo off\r\nsetlocal\r\nif \"%ISENGARD_JAVA%\"==\"\" set ISENGARD_JAVA=java\r\n\
             if \"%ISENGARD_JDTLS_XMX%\"==\"\" set ISENGARD_JDTLS_XMX=1g\r\n\
             set LOMBOK=\r\nif defined ISENGARD_JDTLS_LOMBOK set LOMBOK=\"-javaagent:%ISENGARD_JDTLS_LOMBOK%\"\r\n\
             for %%f in (\"{pkg}\\plugins\\org.eclipse.equinox.launcher_*.jar\") do set JAR=%%f\r\n\
             \"%ISENGARD_JAVA%\" %LOMBOK% {jvm} -Xmx%ISENGARD_JDTLS_XMX% -jar \"%JAR%\" \
             -configuration \"{pkg}\\{config}\" -data \"%ISENGARD_JDTLS_DATA%\" %*\r\n"
        )
    } else {
        format!(
            "#!/bin/sh\nJAR=$(ls \"{pkg}\"/plugins/org.eclipse.equinox.launcher_*.jar | head -n 1)\n\
             exec \"${{ISENGARD_JAVA:-java}}\" ${{ISENGARD_JDTLS_LOMBOK:+\"-javaagent:$ISENGARD_JDTLS_LOMBOK\"}} {JVM} -Xmx\"${{ISENGARD_JDTLS_XMX:-1g}}\" \
             -jar \"$JAR\" -configuration \"{pkg}/{config}\" \
             -data \"${{ISENGARD_JDTLS_DATA:?}}\" \"$@\"\n"
        )
    }
}

fn install_jdtls(recipe: &InstallRecipe, root: &Path) -> Result<(), String> {
    let url = format!(
        "https://download.eclipse.org/jdtls/milestones/{JDTLS_VERSION}/\
         jdt-language-server-{JDTLS_VERSION}-{JDTLS_BUILD}.tar.gz"
    );
    let bytes = download(&url)?;
    let pkg = pkg_dir(root, recipe.pkg_id);
    let _ = fs::remove_dir_all(&pkg);
    fs::create_dir_all(&pkg).map_err(|e| e.to_string())?;
    Archive::new(GzDecoder::new(bytes.as_slice()))
        .unpack(&pkg)
        .map_err(|e| format!("tar.gz extract: {e}"))?;
    if !pkg.join("plugins").is_dir() {
        return Err("jdtls archive has no plugins/ folder".into());
    }
    // Lombok support is optional: a failed fetch must not fail the install.
    // `lombok.jar` lives in `pkg/jdtls`, which was just unpacked fresh.
    if let Err(err) = install_lombok(root) {
        log::warn!("lombok.jar not downloaded: {err}");
    }
    let windows = cfg!(windows);
    let script = jdtls_launcher(&pkg, jdtls_config_dir(), windows);
    let dest = bin_dir(root).join(if windows { "jdtls.cmd" } else { "jdtls" });
    fs::write(&dest, script).map_err(|e| e.to_string())?;
    set_executable(&dest)
}

fn find_member(root: &Path, member: &str) -> Option<PathBuf> {
    let direct = root.join(member);
    if direct.is_file() {
        return Some(direct);
    }
    // Search one level of nesting (zls / lua archives vary).
    let name = Path::new(member).file_name()?.to_str()?;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = fs::read_dir(&dir).ok()?;
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().and_then(|n| n.to_str()) == Some(name) {
                return Some(p);
            }
        }
    }
    None
}

fn install_go(module: &str, version: &str, root: &Path) -> Result<(), String> {
    let bin = bin_dir(root);
    fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let status = crate::process::command("go")
        .args(["install", &format!("{module}@{version}")])
        .env("GOBIN", &bin)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run `go`: {e}"))?;
    if status.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&status.stderr);
    let out = String::from_utf8_lossy(&status.stdout);
    let detail = if err.trim().is_empty() {
        out.trim()
    } else {
        err.trim()
    };
    Err(if detail.is_empty() {
        format!("`go install` failed ({})", status.status)
    } else {
        detail.chars().take(400).collect()
    })
}

fn install_npm(recipe: &InstallRecipe, packages: &[NpmSpec], root: &Path) -> Result<(), String> {
    let pkg = pkg_dir(root, recipe.pkg_id);
    let specs: Vec<String> = packages
        .iter()
        .map(|p| format!("{}@{}", p.name, p.version))
        .collect();
    bun_install(&pkg, &specs)?;

    for bin_name in recipe.bin_names {
        let nm_bin = pkg.join("node_modules").join(".bin").join(bin_name);
        #[cfg(windows)]
        let nm_bin = {
            // bun writes `<name>.exe` (+ `.bunx`) on Windows, npm `<name>.cmd`.
            let dir = pkg.join("node_modules").join(".bin");
            ["exe", "cmd"]
                .map(|ext| dir.join(format!("{bin_name}.{ext}")))
                .into_iter()
                .find(|p| p.is_file())
                .unwrap_or(nm_bin)
        };
        if !nm_bin.is_file() {
            return Err(format!(
                "bun add succeeded but `{}` is missing under node_modules/.bin",
                bin_name
            ));
        }
        write_wrapper(root, bin_name, &nm_bin)?;
    }
    Ok(())
}

/// Fresh `bun add <specs…>` run inside `pkg` (wipes `pkg` first; never global,
/// and the package cache stays in the app data dir). Shared with the agent
/// installer (`acp::install`).
pub fn bun_install(pkg: &Path, specs: &[String]) -> Result<(), String> {
    bun_install_with(pkg, specs, &[]).map(drop)
}

/// [`bun_install`] with extra `bun add` flags; returns bun's own output.
pub fn bun_install_with(pkg: &Path, specs: &[String], extra: &[&str]) -> Result<String, String> {
    let bun =
        crate::runtime::bun_path().ok_or("Bun is not installed — restart Isengard to set it up")?;
    let _ = fs::remove_dir_all(pkg);
    fs::create_dir_all(pkg).map_err(|e| e.to_string())?;
    // Without a `package.json` here, bun walks up to the nearest one (a stray
    // `C:\Users\<name>\package.json`) and installs there, still reporting
    // success while `pkg` stays empty.
    fs::write(
        pkg.join("package.json"),
        "{\"name\":\"isengard-pkg\",\"private\":true}\n",
    )
    .map_err(|e| e.to_string())?;

    let output = bun_add_command(&bun, pkg, specs, extra)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run `bun`: {e}"))?;
    let err = String::from_utf8_lossy(&output.stderr);
    let out = String::from_utf8_lossy(&output.stdout);
    let detail = [err.trim(), out.trim()]
        .iter()
        .filter(|t| !t.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    log::info!(
        "bun add {specs:?} in {}: {} {detail}",
        pkg.display(),
        output.status
    );
    if output.status.success() {
        return Ok(detail);
    }
    Err(if detail.is_empty() {
        format!("`bun add` failed ({})", output.status)
    } else {
        detail.chars().take(400).collect()
    })
}

/// The `bun add` command. It runs *in* `pkg` instead of passing `--cwd <pkg>`,
/// so no path goes through bun's argument parsing (a Windows user name with a
/// space, `C:\Users\ASUS 15`, got "installed" into an empty tree). A cache
/// path with a space moves into `pkg` for the same reason.
fn bun_add_command(
    bun: &Path,
    pkg: &Path,
    specs: &[String],
    extra: &[&str],
) -> std::process::Command {
    let mut cache = crate::runtime::bun_cache_dir();
    if cache.to_string_lossy().contains(' ') {
        cache = pkg.join(".bun-cache");
    }
    let mut cmd = crate::process::command(bun);
    cmd.current_dir(pkg)
        .arg("add")
        .args(extra)
        .args(specs)
        .env("BUN_INSTALL_CACHE_DIR", cache);
    cmd
}

fn bin_path(root: &Path, name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        if !name.ends_with(".exe") && !name.ends_with(".cmd") {
            return bin_dir(root).join(format!("{name}.exe"));
        }
    }
    bin_dir(root).join(name)
}

fn write_wrapper(root: &Path, bin_name: &str, target: &Path) -> Result<(), String> {
    let target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    fs::create_dir_all(bin_dir(root)).map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        let dest = bin_dir(root).join(format!("{bin_name}.cmd"));
        let body = format!("@echo off\r\n\"{}\" %*\r\n", target.display());
        fs::write(&dest, body).map_err(|e| e.to_string())?;
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        let dest = bin_dir(root).join(bin_name);
        let body = format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", target.display());
        fs::write(&dest, body).map_err(|e| e.to_string())?;
        set_executable(&dest)?;
        Ok(())
    }
}

fn write_gzip_file(bytes: &[u8], dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut decoder = GzDecoder::new(bytes);
    let mut out = File::create(dest).map_err(|e| e.to_string())?;
    io::copy(&mut decoder, &mut out).map_err(|e| format!("gunzip: {e}"))?;
    Ok(())
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let cursor = io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|e| format!("zip: {e}"))?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let Some(path) = file.enclosed_name().map(|p| dest.join(p)) else {
            continue;
        };
        if file.is_dir() {
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&path).map_err(|e| e.to_string())?;
        io::copy(&mut file, &mut out).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = file.unix_mode() {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(mode));
            }
        }
    }
    Ok(())
}

fn rename_or_copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_dir_all(from, to)?;
            let _ = fs::remove_dir_all(from);
            Ok(())
        }
    }
}

fn copy_dir_all(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(from).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            copy_dir_all(&src, &dst)?;
        } else {
            fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn set_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).map_err(|e| e.to_string())?.permissions();
        perms.set_mode(perms.mode() | 0o755);
        fs::set_permissions(path, perms).map_err(|e| e.to_string())?;
    }
    let _ = path;
    Ok(())
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let response = ureq::get(url)
        .call()
        .map_err(|e| format!("download failed: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("download HTTP {status}"));
    }
    let mut body = Vec::new();
    response
        .into_body()
        .as_reader()
        .read_to_end(&mut body)
        .map_err(|e| format!("download read: {e}"))?;
    if body.is_empty() {
        return Err("download returned empty body".into());
    }
    Ok(body)
}

/// Delete app-local files for this recipe (never touches system packages).
pub fn run_uninstall(recipe: &InstallRecipe) -> Result<(), String> {
    run_uninstall_in(recipe, &lsp_root())
}

pub fn run_uninstall_in(recipe: &InstallRecipe, root: &Path) -> Result<(), String> {
    for name in recipe.bin_names {
        let p = bin_dir(root).join(name);
        let _ = fs::remove_file(&p);
        #[cfg(windows)]
        {
            let _ = fs::remove_file(bin_dir(root).join(format!("{name}.exe")));
            let _ = fs::remove_file(bin_dir(root).join(format!("{name}.cmd")));
        }
    }
    let pkg = pkg_dir(root, recipe.pkg_id);
    if pkg.exists() {
        fs::remove_dir_all(&pkg).map_err(|e| format!("remove pkg: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
pub fn bun_add_command_for_test(pkg: &Path, specs: &[String]) -> std::process::Command {
    bun_add_command(Path::new("bun"), pkg, specs, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Network: `cargo test -- --ignored bun_recipe_installs_a_working_bun`.
    #[test]
    #[ignore]
    fn bun_recipe_installs_a_working_bun() {
        let tmp = tempfile::tempdir().unwrap();
        run_install_in(&recipe_for_command("bun").unwrap(), tmp.path()).unwrap();
        let bun = resolve_command_in("bun", tmp.path()).unwrap();
        assert!(bun.starts_with(tmp.path()), "app-local, not PATH: {bun:?}");
        let out = std::process::Command::new(bun)
            .arg("--version")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1.4.5");
    }

    /// A stray `package.json` in a parent folder must not capture the install
    /// (it did on Windows: bun said "installed", the agent folder stayed empty).
    /// Network, needs bun on PATH or ~/.bun: `cargo test -- --ignored bun_add_ignores_a_parent_package_json`.
    #[test]
    #[ignore]
    fn bun_add_ignores_a_parent_package_json() {
        let home = tempfile::tempdir().unwrap();
        let user = home.path().join("ASUS 15");
        let pkg = user.join("isengard").join("agents").join("claude");
        fs::create_dir_all(&user).unwrap();
        fs::write(user.join("package.json"), "{\"name\":\"stray\"}").unwrap();
        bun_install_with(&pkg, &["left-pad@1.3.0".into()], &[]).unwrap();
        assert!(pkg.join("node_modules/left-pad/package.json").is_file());
        assert!(
            !user.join("node_modules").exists(),
            "install escaped to the parent"
        );
    }

    #[test]
    fn rust_analyzer_has_binary_recipe() {
        let r = recipe_for_command("rust-analyzer").unwrap();
        assert!(matches!(r.fetch, FetchKind::Binary { .. }));
        assert_eq!(r.bin_names, &["rust-analyzer"]);
    }

    #[test]
    fn jdtls_launcher_wires_env_and_paths() {
        let sh = jdtls_launcher(Path::new("/p/jdtls"), "config_linux", false);
        assert!(sh.starts_with("#!/bin/sh"));
        assert!(sh.contains("${ISENGARD_JAVA:-java}"));
        assert!(sh.contains("-Xmx\"${ISENGARD_JDTLS_XMX:-1g}\""));
        assert!(sh.contains("-configuration \"/p/jdtls/config_linux\""));
        assert!(sh.contains("-data \"${ISENGARD_JDTLS_DATA:?}\""));
        assert!(
            sh.contains("${ISENGARD_JDTLS_LOMBOK:+\"-javaagent:$ISENGARD_JDTLS_LOMBOK\"}"),
            "Lombok agent is one word even when the path has spaces"
        );
        let cmd = jdtls_launcher(Path::new("C:\\p"), "config_win", true);
        assert!(cmd.contains("-Xmx%ISENGARD_JDTLS_XMX%"));
        assert!(cmd.contains("-javaagent:%ISENGARD_JDTLS_LOMBOK%"));
        assert!(cmd.contains("config_win"));
    }

    /// Network + a JDK 21+ (`JAVA_HOME`/PATH `java`):
    /// `cargo test -- --ignored jdtls_recipe_installs_a_launchable_server`.
    #[test]
    #[ignore]
    fn jdtls_recipe_installs_a_launchable_server() {
        use std::io::{BufRead, BufReader, Write};
        let tmp = tempfile::tempdir().unwrap();
        run_install_in(&recipe_for_command("jdtls").unwrap(), tmp.path()).unwrap();
        let launcher = resolve_command_in("jdtls", tmp.path()).unwrap();
        assert!(launcher.starts_with(tmp.path()));
        assert!(
            lombok_jar_path(tmp.path()).is_file(),
            "Install also fetches the Lombok agent"
        );
        let data = tmp.path().join("data");
        let mut child = std::process::Command::new(launcher)
            .env("ISENGARD_JDTLS_DATA", &data)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#;
        let mut stdin = child.stdin.take().unwrap();
        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        stdin.flush().unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut first)
            .unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(first.starts_with("Content-Length"), "got {first:?}");
    }

    #[test]
    fn jdtls_has_install_recipe() {
        assert!(matches!(
            recipe_for_command("jdtls").unwrap().fetch,
            FetchKind::Jdtls
        ));
    }

    #[test]
    fn unknown_command_has_no_recipe() {
        assert!(recipe_for_command("totally-unknown-lsp-xyz").is_none());
    }

    #[test]
    fn basename_from_path() {
        let r = recipe_for_command("/usr/local/bin/gopls").unwrap();
        assert_eq!(r.name, "gopls");
        assert!(matches!(r.fetch, FetchKind::GoInstall { .. }));
    }

    #[test]
    fn pylsp_has_no_download_recipe() {
        assert!(recipe_for_command("pylsp").is_none());
    }

    #[test]
    fn resolve_prefers_app_local_over_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lsp");
        let bin = bin_dir(&root);
        fs::create_dir_all(&bin).unwrap();
        let local = bin.join("fake-lsp-tool");
        fs::write(&local, "#!/bin/sh\n").unwrap();
        set_executable(&local).unwrap();

        let resolved = resolve_command_in("fake-lsp-tool", &root).unwrap();
        assert_eq!(resolved, local);
        assert!(is_app_local_in("fake-lsp-tool", &root));
    }

    #[test]
    fn uninstall_removes_bin_and_pkg() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lsp");
        let bin = bin_dir(&root);
        let pkg = pkg_dir(&root, "demo");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&pkg).unwrap();
        fs::write(bin.join("demo-bin"), "x").unwrap();
        fs::write(pkg.join("marker"), "y").unwrap();

        let recipe = InstallRecipe {
            name: "demo",
            summary: "test",
            pkg_id: "demo",
            bin_names: &["demo-bin"],
            fetch: FetchKind::GoInstall {
                module: "unused",
                version: "v0",
            },
        };
        run_uninstall_in(&recipe, &root).unwrap();
        assert!(!bin.join("demo-bin").exists());
        assert!(!pkg.exists());
    }
}
