use std::{ffi::{OsStr, OsString}, os::unix::ffi::OsStringExt};

use crate::{ConfigMode, Options, RunTarget, error::{Error, Result}};

#[derive(Debug)]
pub enum Command { Help, Version, KernelInstall, PromptInit(Option<String>), Run { target: RunTarget, options: Options } }

pub fn parse<I>(args: I) -> Result<Command> where I: IntoIterator<Item = OsString> {
    let mut args = args.into_iter().skip(1);
    let mut options = Options::default();
    let mut action = None;
    let mut shell_command = None;
    let mut command = Vec::new();

    while let Some(arg) = args.next() {
        if arg == OsStr::new("--") { command.extend(args); break; }
        let Some((flag, inline)) = parse_option(&arg)? else {
            command.push(arg);
            command.extend(args);
            break;
        };
        if inline.is_some() && matches!(flag.as_str(), "help" | "version" | "kernel-install" | "no-config") {
            return Err(usage(format!("--{flag} does not take a value")));
        }
        match flag.as_str() {
            "help" => return Ok(Command::Help),
            "version" => return Ok(Command::Version),
            "kernel-install" | "prompt-init" => {
                if action.is_some() { return Err(not_combined(&flag)); }
                let command = if flag == "kernel-install" { Command::KernelInstall }
                else { Command::PromptInit(inline.map(|value| into_utf8(&flag, value)).transpose()?) };
                action = Some((flag, command));
            }
            "no-config" => set_config(&mut options.config, ConfigMode::None)?,
            "config" => set_config(&mut options.config, ConfigMode::Explicit(take_value(&flag, inline, &mut args)?.into()))?,
            "write" => options.write.push(take_value(&flag, inline, &mut args)?.into()),
            "env-dir" => options.env_dir.push(into_utf8(&flag, take_value(&flag, inline, &mut args)?)?),
            "unset-env" => options.unset_env.push(into_utf8(&flag, take_value(&flag, inline, &mut args)?)?),
            "command" => {
                if shell_command.is_some() { return Err(usage("--command/-c may only be used once")); }
                shell_command = Some(into_utf8(&flag, take_value(&flag, inline, &mut args)?)?);
            }
            _ => return Err(usage(format!("unknown option --{flag}"))),
        }
    }

    if let Some((flag, action)) = action {
        return if options == Options::default() && shell_command.is_none() && command.is_empty() { Ok(action) } else { Err(not_combined(&flag)) };
    }
    let target = match (shell_command, command.is_empty()) {
        (Some(command), true) => RunTarget::ShellCommand(command),
        (Some(_), false) => return Err(usage("use either --command/-c or a direct command, not both")), (None, true) => RunTarget::InteractiveShell,
        (None, false) => RunTarget::Exec(command)
    };
    Ok(Command::Run { target, options })
}

fn usage(message: impl Into<String>) -> Error { Error::Usage(message.into()) }

fn not_combined(flag: &str) -> Error { usage(format!("--{flag} cannot be combined with other options or commands")) }

pub fn help_text(program: &str) -> String {
    format!(
        "Usage: {program} [options] [--] [command [args...]]\n\
\n\
Run commands in a sandbox with writes confined to the current directory\n\
tree plus explicitly allowed paths.\n\
\n\
Options:\n\
  -h, --help             Show this help and exit\n\
      --version          Show version and exit\n\
      --kernel-install   Install Linux sysctl settings and run sysctl --system\n\
      --prompt-init      Print shell code to show a lock icon in sandboxed prompts\n\
  -w, --write PATH       Allow writes to PATH; may be repeated\n\
  -d, --env-dir VAR      Set VAR to .sbrun/VAR; may be repeated\n\
  -u, --unset-env VAR    Remove VAR from the child environment; may be repeated\n\
  -c, --command STRING   Run STRING with $SHELL -lc\n\
      --config PATH      Load PATH as the only config file\n\
      --no-config        Ignore config files\n\
  --                     Stop option parsing\n\
\n\
Behavior:\n\
  With --kernel-install, install /etc/sysctl.d/90-sbrun.conf and apply it (Linux only; run as root).\n\
  With --prompt-init[=bash|zsh], print shell init code for the lock icon prompt hook.\n\
  With no command, start $SHELL as an interactive login shell.\n\
  With -c/--command, run $SHELL -lc STRING.\n\
  Otherwise run the given command directly.\n\
\n\
Config:\n\
  System config: $XDG_CONFIG_DIRS/.../sbrun/config.toml\n\
  User config:   $XDG_CONFIG_HOME/sbrun/config.toml or ~/.config/sbrun/config.toml\n\
  Format: version = 1, write = [\"/path\"], optional_write = [\"/path\"]\n"
    )
}

/// Normalize one argument into a canonical long flag name plus optional inline (`--flag=value`) value. `Ok(None)` means the argument is not an option and starts the command. Unknown options are errors here (short form) or in the caller's match (long form).
fn parse_option(arg: &OsStr) -> Result<Option<(String, Option<OsString>)>> {
    let bytes = arg.as_encoded_bytes();
    if !bytes.starts_with(b"-") || bytes == b"-" { return Ok(None); }
    if let Some(body) = bytes.strip_prefix(b"--") {
        let (name, value) = match body.iter().position(|&b| b == b'=') {
            Some(eq) => (&body[..eq], Some(OsString::from_vec(body[eq + 1..].to_vec()))), None => (body, None)
        };
        let name = std::str::from_utf8(name).map_err(|_| usage("option names must be utf-8"))?;
        return Ok(Some((name.to_string(), value)));
    }
    let text = arg.to_string_lossy();
    let mut chars = text[1..].chars();
    let (Some(short), None) = (chars.next(), chars.next()) else { return Err(usage(format!("unknown option {text}"))); };
    let long = match short {
        'h' => "help", 'w' => "write", 'd' => "env-dir", 'u' => "unset-env", 'c' => "command", _ => return Err(usage(format!("unknown option -{short}")))
    };
    Ok(Some((long.to_string(), None)))
}

fn take_value<I>(flag: &str, inline: Option<OsString>, args: &mut I) -> Result<OsString> where I: Iterator<Item = OsString> {
    inline.or_else(|| args.next()).filter(|value| !value.is_empty()).ok_or_else(|| usage(format!("--{flag} requires a value")))
}

fn set_config(slot: &mut ConfigMode, new: ConfigMode) -> Result<()> {
    if matches!((&*slot, &new), (ConfigMode::Explicit(_), ConfigMode::None) | (ConfigMode::None, ConfigMode::Explicit(_))) {
        return Err(usage("--config and --no-config cannot be used together"));
    }
    *slot = new;
    Ok(())
}

fn into_utf8(flag: &str, value: OsString) -> Result<String> { value.into_string().map_err(|_| usage(format!("--{flag} value must be utf-8"))) }
