use std::{env, ffi::{CString, OsString}, fs, io, os::unix::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}};

use crate::error::{Error, Result};

/// The working directory, the history file and everything the user opted into. Writes anywhere else fail.
#[derive(Debug, Default)]
pub struct AllowedWrites { pub dirs: Vec<PathBuf>, pub files: Vec<PathBuf> }

impl AllowedWrites {
    pub fn contains(&self, path: &Path) -> bool { self.dirs.iter().any(|dir| path.starts_with(dir)) || self.files.iter().any(|file| path == file) }

    /// Whether `dir` is, contains or lies inside a writable path.
    pub fn overlaps(&self, dir: &Path) -> bool { self.dirs.iter().chain(&self.files).any(|path| path.starts_with(dir) || dir.starts_with(path)) }
}

pub fn ensure_real_directory(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() { return Err(Error::Usage(format!("{} exists and is a symlink; refusing to use it", path.display()))); }
            if !meta.is_dir() { return Err(Error::Usage(format!("{} exists and is not a directory", path.display()))); }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => match fs::create_dir(path) {
            Ok(()) => Ok(()), Err(err) if err.kind() == io::ErrorKind::AlreadyExists => ensure_real_directory(path),
            Err(err) => Err(Error::io_path("create directory", path, err))
        },
        Err(err) => Err(Error::io_path("stat directory", path, err)),
    }
}

pub fn expand_home(path: &Path, home: Option<&Path>) -> Result<PathBuf> {
    let bytes = path.as_os_str().as_bytes();
    if !bytes.starts_with(b"~") { return Ok(path.to_path_buf()); }
    let Some(home) = home else { return Err(Error::MissingHomeDirectory { path: path.display().to_string() }); };
    if bytes == b"~" { return Ok(home.to_path_buf()); }
    if !bytes.starts_with(b"~/") { return Err(Error::UnsupportedHomeExpansion(path.display().to_string())); }
    let mut out = home.to_path_buf();
    out.push(OsString::from_vec(bytes[2..].to_vec()));
    Ok(out)
}

pub fn resolve_writes(workdir: &Path, required: &[PathBuf], optional: &[PathBuf], home: Option<&Path>) -> Result<AllowedWrites> {
    let mut allowed = AllowedWrites { dirs: vec![workdir.to_path_buf()], files: Vec::new() };
    for (path, optional) in required.iter().map(|path| (path, false)).chain(optional.iter().map(|path| (path, true))) {
        let expanded = expand_home(path, home)?;
        let (resolved, meta) = match fs::canonicalize(&expanded).and_then(|resolved| fs::metadata(&resolved).map(|meta| (resolved, meta))) {
            Ok(found) => found, Err(err) if optional && matches!(err.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => continue,
            Err(err) => return Err(Error::io_path("resolve writable path", &expanded, err))
        };
        let paths = if meta.is_dir() { &mut allowed.dirs }
        else if meta.is_file() { &mut allowed.files }
        else if optional { continue; } else {
            return Err(Error::Usage(format!("writable path {} resolves to {}, which is not a regular file or directory", path.display(), resolved.display())));
        };
        if !paths.contains(&resolved) { paths.push(resolved); }
    }
    Ok(allowed)
}

pub fn refuse_redirected_regular_stdio(allowed: &AllowedWrites) -> Result<()> {
    if env::var_os("SBRUN_ALLOW_STDIO_REDIRECTS").is_some_and(|value| value == "1") { return Ok(()); }

    for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 { continue; }
        if (unsafe { stat.assume_init() }.st_mode & libc::S_IFMT) != libc::S_IFREG { continue; }

        let Some(path) = fd_path(fd) else {
            return Err(Error::Usage(format!("fd {fd} is redirected to a regular file outside the sandbox check path; refusing to start")));
        };
        let path = fs::canonicalize(&path).unwrap_or(path);
        if !allowed.contains(&path) {
            return Err(Error::Usage(format!(
                "fd {fd} is redirected to {} outside allowed writable paths; refusing to start (set SBRUN_ALLOW_STDIO_REDIRECTS=1 to override)", path.display()
            )));
        }
    }
    Ok(())
}

pub fn path_to_cstring(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| Error::Usage("paths and arguments cannot contain NUL bytes".into()))
}

#[cfg(target_os = "macos")]
fn fd_path(fd: i32) -> Option<PathBuf> {
    let mut raw = vec![0_i8; libc::PATH_MAX as usize];
    if unsafe { libc::fcntl(fd, libc::F_GETPATH, raw.as_mut_ptr()) } == -1 || raw[0] == 0 { return None; }
    Some(OsString::from_vec(unsafe { std::ffi::CStr::from_ptr(raw.as_ptr()) }.to_bytes().to_vec()).into())
}

#[cfg(target_os = "linux")]
fn fd_path(fd: i32) -> Option<PathBuf> { fs::read_link(format!("/proc/self/fd/{fd}")).ok() }
