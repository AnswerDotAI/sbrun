pub mod admin;
mod cli;
pub mod config;
mod error;
pub mod host;
pub mod pathutil;
#[cfg(target_os = "macos")] pub mod profile;
pub mod prompt;
pub mod sandbox;

use std::{collections::HashSet, convert::Infallible, env, ffi::OsString, os::unix::process::CommandExt, path::{Path, PathBuf}, process::{self, Command}};

pub use cli::{Command as CliCommand, parse as parse_cli};
pub use config::ConfigMode;
pub use error::{Error, Result};

pub fn cli_main() {
    let command = parse_cli(env::args_os()).unwrap_or_else(|err| {
        eprint!("sbrun: {err}\n\n{}", cli::HELP);
        process::exit(111);
    });
    if let Err(err) = dispatch(command) {
        eprintln!("sbrun: {err}");
        process::exit(exit_code(&err));
    }
}

fn dispatch(command: CliCommand) -> Result<()> {
    match command {
        CliCommand::Help => print!("{}", cli::HELP), CliCommand::Version => println!("sbrun {}", env!("CARGO_PKG_VERSION")),
        CliCommand::KernelInstall => admin::kernel_install()?, CliCommand::PromptInit(shell) => print!("{}", prompt::init_script(shell.as_deref())?),
        CliCommand::Run { target, options } => match run(target, options)? {}
    }
    Ok(())
}

fn exit_code(err: &Error) -> i32 {
    match err {
        Error::Io { action: "exec", source } => match source.raw_os_error() { Some(libc::ENOENT) => 127, Some(libc::EACCES | libc::ENOEXEC) => 126, _ => 111 },
        _ => 111,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options { pub write: Vec<PathBuf>, pub env_dir: Vec<String>, pub unset_env: Vec<String>, pub config: ConfigMode }

#[derive(Debug, Clone)]
pub enum RunTarget { InteractiveShell, ShellCommand(String), Exec(Vec<OsString>) }

pub fn run(target: RunTarget, mut options: Options) -> Result<Infallible> {
    #[cfg(target_os = "linux")] let dropped = sandbox::temporarily_drop_to_real_user()?;

    let host = host::current()?;
    let workdir = env::current_dir().map_err(|err| Error::io("get current directory", err))?;
    let workdir = workdir.canonicalize().map_err(|err| Error::io_path("resolve current directory", &workdir, err))?;

    dedup_validate_env_names(&mut options.env_dir, &mut options.unset_env)?;
    let config = config::load(&options.config, host.home.as_deref())?;

    let mut required = config.required;
    required.append(&mut options.write);
    let mut allowed = pathutil::resolve_writes(&workdir, &required, &config.optional, host.home.as_deref())?;
    pathutil::refuse_redirected_regular_stdio(&allowed)?;

    let histfile = host.home.as_ref().map(|home| home.join(host::history_file_name(&host.shell)));
    #[cfg(target_os = "linux")] let histfile = histfile.filter(|path| ensure_file(path));
    let mut command = child_command(target, &host, &workdir, histfile.as_deref(), &options)?;
    allowed.files.extend(histfile);
    host::close_extra_fds();

    #[cfg(target_os = "linux")]
    if dropped { sandbox::restore_root()?; }
    sandbox::apply(&allowed)?;
    Err(Error::io("exec", command.exec()))
}

pub fn dedup_validate_env_names(env_dir: &mut Vec<String>, unset_env: &mut Vec<String>) -> Result<()> {
    dedup(env_dir);
    dedup(unset_env);

    for name in env_dir.iter().chain(unset_env.iter()) { if !valid_env_name(name) { return Err(Error::InvalidEnvName(name.clone())); } }
    for name in unset_env.iter() {
        if reserved_unset_env(name) { return Err(Error::ReservedUnsetEnv(name.clone())); }
        if env_dir.contains(name) { return Err(Error::ConflictingEnv(name.clone())); }
    }
    Ok(())
}

fn prepare_env_dirs(workdir: &Path, env_dir: &[String]) -> Result<Option<PathBuf>> {
    if env_dir.is_empty() { return Ok(None); }
    let root = workdir.join(".sbrun");
    pathutil::ensure_real_directory(&root)?;
    for name in env_dir { pathutil::ensure_real_directory(&root.join(name))?; }
    Ok(Some(root))
}

/// The Linux sandbox can only bind-mount existing regular files, so the history file must exist before entering the sandbox. Failure just means no history.
#[cfg(target_os = "linux")]
fn ensure_file(path: &Path) -> bool {
    std::fs::OpenOptions::new().append(true).create(true).open(path).and_then(|f| f.metadata()).is_ok_and(|m| m.is_file())
}

fn child_command(target: RunTarget, host: &host::Host, workdir: &Path, histfile: Option<&Path>, options: &Options) -> Result<Command> {
    let envdir_root = prepare_env_dirs(workdir, &options.env_dir)?;
    let mut cmd = target_command(target, &host.shell)?;
    cmd.current_dir(workdir);
    for key in ["BASH_ENV", "ENV", "SBRUN_ALLOW_STDIO_REDIRECTS", "LD_LIBRARY_PATH"] { cmd.env_remove(key); }
    #[cfg(target_os = "macos")]
    for key in ["DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH", "DYLD_FRAMEWORK_PATH"] { cmd.env_remove(key); }
    #[cfg(target_os = "linux")]
    cmd.env_remove("LD_PRELOAD");
    for name in &options.unset_env { cmd.env_remove(name); }

    if env::var_os("PATH").is_none() {
        let path = if cfg!(target_os = "macos") { "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" }
        else { "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" };
        cmd.env("PATH", path);
    }
    cmd.env("PWD", workdir).env("TMPDIR", "/tmp").env("SHELL", &host.shell).env("SBRUN_ACTIVE", "1");
    if let Some(home) = &host.home { cmd.env("HOME", home); }
    if let Some(user) = &host.user { cmd.env("USER", user).env("LOGNAME", user); }
    if let Some(path) = histfile { cmd.env("HISTFILE", path); }
    else { cmd.env_remove("HISTFILE"); }
    if host::shell_is_bash(&host.shell) { cmd.env("BASH_SILENCE_DEPRECATION_WARNING", "1"); }
    else { cmd.env_remove("BASH_SILENCE_DEPRECATION_WARNING"); }
    if let Some(root) = envdir_root { for name in &options.env_dir { cmd.env(name, root.join(name)); } }
    Ok(cmd)
}

fn target_command(target: RunTarget, shell: &Path) -> Result<Command> {
    let mut command = Command::new(shell);
    match target {
        RunTarget::InteractiveShell => { command.arg("-i").arg0(host::login_arg0(shell)); }
        RunTarget::ShellCommand(text) => { command.arg("-lc").arg(text); }
        RunTarget::Exec(argv) => {
            let [program, args @ ..] = &argv[..] else { return Err(Error::Usage("direct command cannot be empty".into())); };
            command = Command::new(program);
            command.args(args);
        }
    }
    Ok(command)
}

fn dedup(values: &mut Vec<String>) {
    let mut seen = HashSet::new();
    values.retain(|value| seen.insert(value.clone()));
}

fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic()) && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn reserved_unset_env(name: &str) -> bool {
    matches!(
        name, "PATH" | "PWD" | "HOME" | "TMPDIR" | "HISTFILE" | "SHELL" | "SBRUN_ACTIVE" | "USER" | "LOGNAME" | "TERM" | "LANG" | "LC_ALL" | "LC_CTYPE"
            | "BASH_SILENCE_DEPRECATION_WARNING"
    )
}
