//! Shell hooks that print the `OSC 133` marks `shell_marks` reads. They source
//! the user's own startup files first, so the shell behaves as it did before.
//! Written under the cache dir at spawn. Best effort: a shell we do not know,
//! or a cache dir we cannot write, simply runs without them.

use std::path::{Path, PathBuf};

/// What to add to the shell's command line and environment.
#[derive(Default)]
pub struct Hooks {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

const BASH_RC: &str = r#"# Isengard shell integration (reports failed commands).
[ -f ~/.bashrc ] && . ~/.bashrc
__isengard_precmd() { local s=$?; printf '\033]133;D;%s\007' "$s"; return "$s"; }
PS0="${PS0}"$'\033]133;C\007'
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
  PROMPT_COMMAND=(__isengard_precmd "${PROMPT_COMMAND[@]}")
else
  PROMPT_COMMAND="__isengard_precmd${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
fi
"#;

const ZSH_ENV: &str = "[[ -f ${ISENGARD_USER_ZDOTDIR:-$HOME}/.zshenv ]] && source ${ISENGARD_USER_ZDOTDIR:-$HOME}/.zshenv\n";
const ZSH_PROFILE: &str = "[[ -f ${ISENGARD_USER_ZDOTDIR:-$HOME}/.zprofile ]] && source ${ISENGARD_USER_ZDOTDIR:-$HOME}/.zprofile\n";
const ZSH_RC: &str = r#"# Isengard shell integration (reports failed commands).
ZDOTDIR=${ISENGARD_USER_ZDOTDIR:-$HOME}
[[ -f $ZDOTDIR/.zshrc ]] && source $ZDOTDIR/.zshrc
if [[ -z $ISENGARD_USER_ZDOTDIR ]]; then unset ZDOTDIR; else ZDOTDIR=$ISENGARD_USER_ZDOTDIR; fi
unset ISENGARD_USER_ZDOTDIR
__isengard_preexec() { printf '\033]133;C\007' }
__isengard_precmd() { local s=$?; printf '\033]133;D;%s\007' $s; return $s }
preexec_functions+=(__isengard_preexec)
precmd_functions=(__isengard_precmd $precmd_functions)
"#;

const FISH_INIT: &str = r"function __isengard_pre --on-event fish_preexec; printf '\033]133;C\007'; end; function __isengard_post --on-event fish_postexec; printf '\033]133;D;%s\007' $status; end";

/// Hooks for `program` when it is a shell we know how to instrument.
pub fn hooks(program: &str) -> Hooks {
    if cfg!(windows) {
        return Hooks::default();
    }
    let name = Path::new(program)
        .file_stem()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let Some(dir) = dirs::cache_dir().map(|d| d.join("isengard").join("shell")) else {
        return Hooks::default();
    };
    let made = match name.as_str() {
        // macOS runs bash as a login shell, which ignores --rcfile (and its
        // system bash has no PS0): leave it alone.
        "bash" if !cfg!(target_os = "macos") => bash(&dir),
        "zsh" => zsh(&dir),
        "fish" => Some(Hooks {
            args: vec!["--init-command".into(), FISH_INIT.into()],
            env: Vec::new(),
        }),
        _ => None,
    };
    made.unwrap_or_else(|| {
        if matches!(name.as_str(), "bash" | "zsh") {
            log::warn!("terminal: could not write shell integration under {dir:?}");
        }
        Hooks::default()
    })
}

fn bash(dir: &Path) -> Option<Hooks> {
    let rc = write(dir, "bashrc", BASH_RC)?;
    Some(Hooks {
        args: vec!["--rcfile".into(), rc.to_string_lossy().into_owned()],
        env: Vec::new(),
    })
}

fn zsh(dir: &Path) -> Option<Hooks> {
    let zdir = dir.join("zsh");
    for (file, body) in [
        (".zshenv", ZSH_ENV),
        (".zprofile", ZSH_PROFILE),
        (".zshrc", ZSH_RC),
    ] {
        write(&zdir, file, body)?;
    }
    let user = std::env::var("ZDOTDIR").unwrap_or_default();
    Some(Hooks {
        args: Vec::new(),
        env: vec![
            ("ZDOTDIR".into(), zdir.to_string_lossy().into_owned()),
            ("ISENGARD_USER_ZDOTDIR".into(), user),
        ],
    })
}

fn write(dir: &Path, name: &str, body: &str) -> Option<PathBuf> {
    let path = dir.join(name);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == body) {
        return Some(path);
    }
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&path, body).ok()?;
    Some(path)
}
