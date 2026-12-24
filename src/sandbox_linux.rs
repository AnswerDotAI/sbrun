use std::{ffi::CStr, fs, path::Path};

use crate::{error::{Error, Result}, pathutil::{AllowedWrites, path_to_cstring}};

/// Under a setuid install, act as the calling user until `restore_root`. Returns whether that changed anything.
pub fn temporarily_drop_to_real_user() -> Result<bool> {
    let uid = unsafe { libc::getuid() };
    if !is_privileged() || uid == 0 { return Ok(false); }
    check(unsafe { libc::seteuid(uid) }, "seteuid(real uid)")?;
    Ok(true)
}

pub fn restore_root() -> Result<()> { check(unsafe { libc::seteuid(0) }, "seteuid(0)") }

/// Root can mount in its own user namespace and drops to the calling user afterwards. Anyone else needs a new user namespace first.
pub fn apply(allowed: &AllowedWrites) -> Result<()> {
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let privileged = is_privileged();
    check(unsafe { libc::unshare(libc::CLONE_NEWNS | if privileged { 0 } else { libc::CLONE_NEWUSER }) }, "unshare")?;
    if !privileged {
        let files =
            [("/proc/self/setgroups", "deny".into()), ("/proc/self/uid_map", format!("{uid} {uid} 1")), ("/proc/self/gid_map", format!("{gid} {gid} 1"))];
        for (path, text) in files { fs::write(path, text).map_err(|e| Error::io_path("write", Path::new(path), e))?; }
    }
    setup_mounts(allowed)?;
    if privileged { permanently_drop_privileges(uid, gid)?; }
    check(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) }, "prctl(NO_NEW_PRIVS)")
}

fn setup_mounts(allowed: &AllowedWrites) -> Result<()> {
    check(mount(c"none", c"/", c"none", libc::MS_PRIVATE | libc::MS_REC, c""), "make-private")?;
    bind(Path::new("/"), true)?;
    // A private tmpfs keeps TMPDIR=/tmp usable when /tmp is otherwise read-only, but would hide any writable path under /tmp, or /tmp itself when it's writable.
    if !allowed.overlaps(Path::new("/tmp")) { check(mount(c"tmpfs", c"/tmp", c"tmpfs", libc::MS_NOSUID | libc::MS_NODEV, c"size=256M"), "tmpfs")?; }
    for path in allowed.dirs.iter().chain(&allowed.files) { bind(path, false)?; }
    // Try to remount /proc for the new namespace (non-fatal)
    let _ = mount(c"proc", c"/proc", c"proc", libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC, c"");
    Ok(())
}

/// Mount `source` on `target`. The kernel ignores `source`, `kind` and `data` when `flags` only bind or change a mount.
fn mount(source: &CStr, target: &CStr, kind: &CStr, flags: libc::c_ulong, data: &CStr) -> libc::c_int {
    unsafe { libc::mount(source.as_ptr(), target.as_ptr(), kind.as_ptr(), flags, data.as_ptr().cast()) }
}

fn permanently_drop_privileges(uid: libc::uid_t, gid: libc::gid_t) -> Result<()> {
    check(unsafe { libc::setresgid(gid, gid, gid) }, "setresgid")?;
    check(unsafe { libc::setresuid(uid, uid, uid) }, "setresuid")?;
    if unsafe { libc::geteuid() != uid || libc::getegid() != gid } { return Err(Error::Sandbox("failed to drop privileges permanently".into())); }
    Ok(())
}

fn is_privileged() -> bool { unsafe { libc::geteuid() == 0 } }

/// Mount `path` onto itself, so that its own flags decide whether it's writable.
fn bind(path: &Path, readonly: bool) -> Result<()> {
    let target = path_to_cstring(path)?;
    let failed = |action| Err(Error::io_path(action, path, std::io::Error::last_os_error()));
    if mount(&target, &target, c"none", libc::MS_BIND | libc::MS_REC, c"") != 0 { return failed("bind-mount"); }
    let (attr_set, attr_clr, flags) = if readonly { (libc::MOUNT_ATTR_RDONLY | libc::MOUNT_ATTR_NOSUID, 0, libc::AT_RECURSIVE) }
    else { (libc::MOUNT_ATTR_NOSUID | libc::MOUNT_ATTR_NODEV, libc::MOUNT_ATTR_RDONLY, 0) };
    let attr = libc::mount_attr { attr_set, attr_clr, propagation: 0, userns_fd: 0 };
    if unsafe { libc::syscall(libc::SYS_mount_setattr, libc::AT_FDCWD, target.as_ptr(), flags, &attr, size_of_val(&attr)) } != 0 {
        return failed("mount_setattr");
    }
    Ok(())
}

fn check(ret: libc::c_int, action: &'static str) -> Result<()> { if ret != 0 { return Err(Error::io(action, std::io::Error::last_os_error())); } Ok(()) }
