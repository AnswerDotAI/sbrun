use std::env;

use crate::error::{Error, Result};

/// Shell code that shows a lock before the prompt inside a sandbox, for the shell with this name or path. Defaults to `$SHELL`.
pub fn init_script(shell: Option<&str>) -> Result<&'static str> {
    let default = env::var_os("SHELL").unwrap_or_default();
    match shell.unwrap_or(&default.to_string_lossy()).rsplit('/').next() {
        Some("bash") => Ok(BASH), Some("zsh") => Ok(ZSH), _ if shell.is_some() => Err(Error::Usage("--prompt-init only supports bash and zsh".into())),
        _ => Err(Error::Usage("could not infer shell for --prompt-init; use --prompt-init=bash or --prompt-init=zsh".into()))
    }
}

const BASH: &str = r#"sbrun_prompt_prefix() {
  [[ ${SBRUN_ACTIVE:-} == 1 ]] || return
  case $PS1 in
    '🔒 '*) ;;
    *) PS1="🔒 $PS1" ;;
  esac
}

case "$(declare -p PROMPT_COMMAND 2>/dev/null)" in
  "declare -a "*)
    case " ${PROMPT_COMMAND[*]} " in
      *" sbrun_prompt_prefix "*) ;;
      *) PROMPT_COMMAND+=(sbrun_prompt_prefix) ;;
    esac
    ;;
  *)
    case ";${PROMPT_COMMAND:-};" in
      *";sbrun_prompt_prefix;"*) ;;
      *) PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND; }sbrun_prompt_prefix" ;;
    esac
    ;;
esac
"#;

const ZSH: &str = r#"sbrun_prompt_prefix() {
  [[ ${SBRUN_ACTIVE:-} == 1 ]] || return
  case $PROMPT in
    '🔒 '*) ;;
    *) PROMPT="🔒 $PROMPT" ;;
  esac
}

typeset -ga precmd_functions
case " ${precmd_functions[*]} " in
  *" sbrun_prompt_prefix "*) ;;
  *) precmd_functions+=(sbrun_prompt_prefix) ;;
esac
"#;
