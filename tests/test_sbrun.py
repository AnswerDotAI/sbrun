import os, subprocess, platform, pytest, tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent.parent
SBRUN = ROOT / "target/debug/sbrun"
IS_LINUX = platform.system() == "Linux"

def sbrun(*args, env_override=None, cwd=None, stdout=subprocess.PIPE, allow_fail=False):
    env = {**os.environ, "SBRUN_ALLOW_STDIO_REDIRECTS": "0", "XDG_CONFIG_DIRS": "/nonexistent", "XDG_CONFIG_HOME": "/nonexistent"}
    if env_override: env.update(env_override)
    r = subprocess.run([SBRUN, *args], stdout=stdout, stderr=subprocess.PIPE, text=True, env=env, cwd=cwd)
    if not allow_fail: assert r.returncode == 0, f"sbrun failed:\nstdout: {r.stdout}\nstderr: {r.stderr}"
    return r

# -- CLI basics --

def test_help():
    r = sbrun("--help")
    for flag in ("--kernel-install", "--write PATH", "--env-dir VAR", "--unset-env VAR", "--config PATH", "--no-config"): assert flag in r.stdout

def test_version():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    assert sbrun("--version").stdout.strip() == f"sbrun {version}"

def test_unknown_option():
    r = sbrun("--bogus", allow_fail=True)
    assert r.returncode != 0
    assert "unknown option --bogus" in r.stderr

def test_command_not_found_exit_127():
    r = sbrun("--no-config", "--", "sbrun-no-such-cmd", allow_fail=True)
    assert r.returncode == 127

def test_command_not_executable_exit_126(tmp_path):
    script = tmp_path / "noexec.sh"
    script.write_text("#!/bin/sh\necho hi\n")
    r = sbrun("--no-config", "--", str(script), cwd=tmp_path, allow_fail=True)
    assert r.returncode == 126

def test_kernel_install_requires_linux_root_or_sudo():
    if IS_LINUX and os.getuid() == 0 and os.geteuid() == 0: pytest.skip("would modify host sysctl config")
    r = sbrun("--kernel-install", allow_fail=True)
    assert r.returncode != 0
    expected = "only available on linux" if not IS_LINUX else "requires running as root"
    assert expected in r.stderr.lower()

# -- Environment --

def test_sbrun_active(): assert sbrun("--no-config", "--", "sh", "-c", "echo $SBRUN_ACTIVE").stdout.strip() == "1"

def test_tmpdir(): assert sbrun("--no-config", "--", "sh", "-c", "echo $TMPDIR").stdout.strip() == "/tmp"

def test_home_preserved():
    home = os.environ.get("HOME", "")
    assert sbrun("--no-config", "--", "sh", "-c", "echo $HOME").stdout.strip() == home

def test_unset_env():
    r = sbrun("--no-config", "--unset-env", "SECRET", "--", "sh", "-c", "echo ${SECRET:-gone}", env_override={"SECRET": "hunter2"})
    assert r.stdout.strip() == "gone"

def test_direct_command(): assert sbrun("--no-config", "--", "sh", "-c", "echo direct").stdout.strip() == "direct"

def test_env_dir(tmp_path):
    r = sbrun("--no-config", "-d", "MYDIR", "--", "sh", "-c", 'echo "$MYDIR" && touch "$MYDIR/ok" && echo ok', cwd=tmp_path)
    lines = r.stdout.strip().splitlines()
    assert lines[0] == str(tmp_path / ".sbrun" / "MYDIR")
    assert lines[-1] == "ok"
    assert (tmp_path / ".sbrun" / "MYDIR" / "ok").exists()

def test_shell_command():
    r = sbrun("--no-config", "-c", "echo shell")
    assert r.stdout.strip() == "shell"

# -- Sandbox enforcement --

def test_cwd_writable(tmp_path):
    r = sbrun("--no-config", "--", "sh", "-c", "touch testfile && echo ok", cwd=tmp_path)
    assert r.stdout.strip() == "ok"

@pytest.mark.parametrize("path", [Path("/"), Path.home()])
def test_readonly(path):
    r = sbrun("--no-config", "--", "touch", path / ".sbrun-nope", allow_fail=True)
    assert r.returncode != 0 and "touch:" in r.stderr

def test_tmp_writable():
    with TemporaryDirectory(dir="/tmp") as tmp:
        sbrun("--no-config", "-w", "/tmp", "--", "touch", Path(tmp) / "ok")

def test_extra_dir_writable(tmp_path):
    work, extra = tmp_path / "work", tmp_path / "extra"
    work.mkdir()
    extra.mkdir()
    cmd = ("--", "touch", extra / "ok")
    r = sbrun("--no-config", *cmd, cwd=work, allow_fail=True)
    assert r.returncode != 0
    assert "Read-only file system" in r.stderr or "Operation not permitted" in r.stderr
    sbrun("--no-config", "-w", extra, *cmd, cwd=work)

def test_subdir_creation(tmp_path):
    r = sbrun("--no-config", "--", "sh", "-c", "mkdir -p a/b/c && echo hello > a/b/c/f && cat a/b/c/f", cwd=tmp_path)
    assert r.stdout.strip() == "hello"

# -- Reads --

def test_read_system_files():
    r = sbrun("--no-config", "--", "sh", "-c", "head -1 /etc/hosts")
    assert r.stdout.strip() != ""

def test_binaries_on_path():
    r = sbrun("--no-config", "--", "sh", "-c", "which sh")
    assert "/sh" in r.stdout.strip()

# -- Config --

def test_explicit_config(tmp_path):
    cfg = tmp_path / "config.toml"
    cfg.write_text(f'write = ["{tmp_path}"]')
    sbrun("--config", cfg, "--", "touch", tmp_path / "ok")

def test_xdg_config(tmp_path):
    xdg = tmp_path / "sbrun"
    xdg.mkdir()
    (xdg / "config.toml").write_text(f'write = ["{tmp_path}"]')
    sbrun("--", "touch", tmp_path / "ok", env_override={"XDG_CONFIG_HOME": str(tmp_path)})

def test_missing_config_fails():
    r = sbrun("--config", "/nonexistent/config.toml", "--", "echo", "hi", allow_fail=True)
    assert r.returncode != 0
    assert "config" in r.stderr.lower()

def test_auto_creates_default_config(tmp_path):
    xdg = tmp_path / "xdg"
    cfg_path = xdg / "sbrun" / "config.toml"
    assert not cfg_path.exists()
    # First run creates the config
    env = {"XDG_CONFIG_HOME": str(xdg)}
    sbrun("--", "true", env_override=env)
    assert cfg_path.exists()
    content = cfg_path.read_text()
    assert "version = 1" in content
    assert "optional_write" in content
    # Second run should not print creation message
    r = sbrun("--", "true", env_override=env)
    assert "created default config" not in r.stderr

# -- Redirect blocking --

def test_redirect_outside_workdir_blocked(tmp_path):
    work = tmp_path / "work"
    work.mkdir()
    with (tmp_path / "output").open("w") as f:
        r = sbrun("--no-config", "--", "echo", "blocked", cwd=work, stdout=f, allow_fail=True)
    assert r.returncode != 0
    assert "outside allowed writable paths" in r.stderr
