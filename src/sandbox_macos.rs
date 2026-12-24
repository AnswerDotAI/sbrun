use std::{ffi::{CStr, CString, c_char, c_int}, ptr};

use crate::{error::{Error, Result}, host, pathutil::AllowedWrites, profile};

#[link(name = "sandbox")]
unsafe extern "C" { fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int; }

pub fn apply(allowed: &AllowedWrites) -> Result<()> {
    let profile = CString::new(profile::build(allowed, &host::tty_path())?).map_err(|_| Error::Usage("sandbox profile contains NUL bytes".into()))?;
    let mut error = ptr::null_mut();
    // Without flags, `profile` is the profile's text and not the name of a built-in one.
    if unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) } != 0 {
        return Err(Error::Sandbox(unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned()));
    }
    Ok(())
}
