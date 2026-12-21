# sbrun

`sbrun` launches commands in a sandbox that only allows writes beneath the current directory tree plus paths you explicitly opt into.

- **macOS**: uses the Seatbelt sandbox via `libsandbox`
- **Linux**: uses unprivileged user namespaces + mount namespaces (inspired by [bubblewrap](https://github.com/containers/bubblewrap)) by default; when the native `sbrun` binary is installed setuid root, it automatically switches to a privileged mount-namespace backend

The Rust crate builds one `sbrun` executable and selects the sandbox backend at compile time.

## Install

Install the latest release (macOS Apple Silicon only):

```sh
curl -fsSL https://raw.githubusercontent.com/AnswerDotAI/sbrun/main/install.sh | bash
```

On Linux, install the Python package (which includes the `sbrun` command) or build from source:

```sh
pip install sbrun
```

On Ubuntu 24.04 and later, the default Linux backend requires this one-time setup to allow unprivileged user namespaces:

```sh
sudo sbrun --kernel-install
```

This applies the required system-wide kernel settings immediately and persists them across reboots in `/etc/sysctl.d/90-sbrun.conf`. See the [Linux platform notes](#linux) for details and the alternative setuid setup.

Build locally:

```sh
cargo build --release
```

Install the command into an active virtualenv:

```sh
maturin develop --release
```

## Use

Start an interactive login shell:

```sh
cd /path/to/project
sbrun
```

Run a command directly:

```sh
cd /path/to/project
sbrun python3 app.py
```

Run a shell snippet with your current `$SHELL`:

```sh
cd /path/to/project
sbrun -c 'touch ok.txt && echo hello'
```

Allow writes to an extra directory:

```sh
cd /path/to/project
sbrun --write /tmp -- python3 -c 'open("/tmp/sbrun-demo", "w").write("ok")'
```

Set environment variables to project-local directories:

```sh
cd /path/to/project
sbrun --env-dir IPYTHONDIR --env-dir MPLCONFIGDIR -- ipython
```

Remove selected variables from the child environment:

```sh
cd /path/to/project
sbrun --unset-env GITHUB_API_KEY --unset-env OPENAI_API_KEY -- python3 app.py
```

If the command name itself starts with `-`, use `--` to stop option parsing:

```sh
cd /path/to/project
sbrun -- ./-strange-binary
```

Help and version:

```sh
sbrun --help
sbrun --version
```

Install the persistent Linux sysctl fix and apply it:

```sh
sudo sbrun --kernel-install
```

## CLI

- `-w, --write PATH`: allow writes to a regular file or directory; repeatable
- `-d, --env-dir VAR`: set `VAR` to `.sbrun/VAR`; repeatable
- `-u, --unset-env VAR`: remove `VAR` from the child environment; repeatable
- `-c, --command STRING`: run `$SHELL -lc STRING`
- `--kernel-install`: install `/etc/sysctl.d/90-sbrun.conf` and run `sysctl --system` (Linux only; must be root, e.g. via `sudo`)
- `--prompt-init[=bash|zsh]`: print shell code for the lock icon prompt hook
- `--config PATH`: load that TOML file and ignore the standard config locations
- `--no-config`: ignore config files entirely
- `--`: stop parsing `sbrun` options

Behavior:

- with no command, `sbrun` launches your `$SHELL` as an interactive login shell
- with `-c/--command`, `sbrun` runs `$SHELL -lc STRING`
- with `--kernel-install`, `sbrun` installs the persistent Linux sysctl config and runs `sysctl --system`
- otherwise `sbrun` `exec`s the given command directly
- `SBRUN_ACTIVE=1` is exported in the child environment
- `HOME` stays your real home directory when one is available
- `TMPDIR` is set to `/tmp`
- the shell history file is writable by default
- file descriptors above stderr are closed before the command runs
- stdout/stderr redirected to regular files outside allowed writable paths are rejected unless `SBRUN_ALLOW_STDIO_REDIRECTS=1`
- exit codes: 127 if the command is not found, 126 if it is not executable, 111 for other `sbrun` errors

To add a lock icon to sandboxed bash or zsh prompts, put this in your `~/.bashrc` or `~/.zshrc`:

```sh
eval "$(sbrun --prompt-init)"
```

If shell autodetection gets the wrong shell, use one of:

```sh
eval "$(sbrun --prompt-init=bash)"
eval "$(sbrun --prompt-init=zsh)"
```

The generated hook uses `SBRUN_ACTIVE` and preserves existing bash `PROMPT_COMMAND` and zsh `precmd_functions` hooks.

## Config

`sbrun` reads TOML config from:

- `$XDG_CONFIG_DIRS/.../sbrun/config.toml`
- `$XDG_CONFIG_HOME/sbrun/config.toml`
- `~/.config/sbrun/config.toml` when `XDG_CONFIG_HOME` is unset

`--config PATH` replaces those defaults with one explicit file. `--no-config` skips config loading entirely.

Example:

```toml
version = 1

write = ["/tmp", "/Volumes/scratch"]
optional_write = [
  "~/.cache",
  "~/Library/Caches",
]
```

Rules:

- `version` must be `1` when present
- `write` entries are required and error if they do not resolve
- `optional_write` entries are ignored when they do not resolve
- config paths must be absolute or start with `~/`
- `env_dir` and `unset_env` are CLI-only

On first run, if no config file exists, `sbrun` auto-creates `~/.config/sbrun/config.toml` with sensible platform defaults (writable `/tmp`, `~/.cache`, `~/.config`, etc). The defaults are also shipped in the repo as `sbrun.default.macos.toml` and `sbrun.default.linux.toml`.

## Platform notes

### macOS

The sandbox is applied via the Seatbelt profile language and `libsandbox`. All reads are allowed; writes are confined to the working directory and configured paths.

### Linux

The sandbox uses unprivileged user namespaces (`CLONE_NEWUSER`) and mount namespaces (`CLONE_NEWNS`), the same approach used by [bubblewrap](https://github.com/containers/bubblewrap). The root filesystem is bind-mounted read-only, then writable paths are bind-mounted back on top. Default installs require neither root nor setuid.

When neither the working directory nor any allowed write path is under `/tmp`, a private 256M tmpfs is mounted on `/tmp` so that `TMPDIR` stays usable; its contents are discarded when the sandbox exits. When `/tmp` is writable (the default config allows it), the real shared `/tmp` is used, as on macOS.

If the native `sbrun` binary is installed root-owned and setuid, `sbrun` automatically switches to a privileged Linux backend. In that mode it skips `CLONE_NEWUSER`, sets up the mount namespace as root, then drops back to the calling user before `exec()`. That avoids AppArmor's unprivileged user namespace restriction without changing kernel settings.

Example optional install:

```sh
sudo install -o root -g root -m 4755 ./target/release/sbrun /usr/local/bin/sbrun
```

The setuid mode only applies to the native binary, not a Python console-script wrapper.

Requires `kernel.unprivileged_userns_clone=1` (the default on most distros).

On Ubuntu 24.04 and later, the default AppArmor policy restricts the unprivileged user namespaces that `sbrun` needs. Use one of the setup options below before running sandboxed commands. Without this setup, `sbrun` typically fails before starting your command with an error like:

- `write /proc/self/setgroups: Permission denied`
- `write /proc/self/uid_map: Operation not permitted`

You can confirm the host setup with:

```sh
unshare --user --map-root-user --mount sh -c 'id -u; mount | head -1'
```

If that fails, `sbrun` will fail too.

Two ways to make `sbrun` work on affected Ubuntu systems:

1. keep the default unprivileged install and let `sbrun` install the persistent host setting:

```sh
sudo sbrun --kernel-install
```

That writes:

```sh
cat <<'EOF'
kernel.unprivileged_userns_clone=1
kernel.apparmor_restrict_unprivileged_userns=0
EOF
```

and then runs `sysctl --system`.

2. install the native `sbrun` binary setuid root instead, which needs no
kernel setting change:

```sh
sudo install -o root -g root -m 4755 sbrun /usr/local/bin/sbrun
```

GitHub Actions applies the same user-namespace settings on its Linux runners before running the full sandbox integration suite.

## Python

The Python package installs the `sbrun` executable. To replace the current Python process with a sandboxed command, use `os.execvp`:

```python
import os

os.execvp("sbrun", [
    "sbrun", "--write", "/tmp", "--env-dir", "IPYTHONDIR", "--unset-env", "GITHUB_API_KEY",
    "--", "python3", "app.py"])
```

If Python can't start `sbrun`, `os.execvp` raises `OSError`. Once `sbrun` starts, failures use the CLI exit codes above. Use `subprocess.run` instead to return to Python when the command exits.

## Development

Build, test, and release notes live in [`DEV.md`](DEV.md).
