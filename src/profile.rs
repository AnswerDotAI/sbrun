use std::path::Path;

use crate::{error::{Error, Result}, pathutil::AllowedWrites};

const BASE: &str = r#"(version 1)
(deny default)
(import "system.sb")

; behave like a normal shell, but only allow writes to the paths listed at the end
(allow process*)
(allow network*)
(allow sysctl-read)
(allow file-read*)

; common special files and tty ioctls for interactive tools
(allow file-read-data
    (literal "/dev/random")
    (literal "/dev/urandom"))
(allow file-read-data file-write-data file-ioctl
    (literal "/dev/null")
    (literal "/dev/tty")
    (literal "/dev/ptmx")
    (regex #"^/dev/ttys[0-9]+$"))
"#;

pub fn build(allowed: &AllowedWrites, tty: &Path) -> Result<String> {
    let mut out = format!("{BASE}(allow file-read-data file-write-data file-ioctl (literal {}))\n(allow file-write*\n", quote(tty)?);
    for dir in &allowed.dirs { out += &format!("    (subpath {})\n", quote(dir)?); }
    for file in &allowed.files { out += &format!("    (literal {})\n", quote(file)?); }
    Ok(out + ")\n")
}

fn quote(path: &Path) -> Result<String> {
    let Some(text) = path.to_str() else { return Err(Error::Usage(format!("sandbox path is not valid UTF-8: {}", path.display()))); };
    if text.contains(['\n', '\r']) { return Err(Error::PathContainsNewline(text.to_owned())); }
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}
