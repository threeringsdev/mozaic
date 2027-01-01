use std::io::{Error, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use anyhow::Context;

pub fn tool(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    command
}

pub fn ran(command: &mut Command) -> anyhow::Result<Output> {
    command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {}", command.get_program().display()))
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

pub fn enough_space(folder: &Path, needed: u64) -> anyhow::Result<()> {
    let name = std::ffi::CString::new(folder.as_os_str().as_bytes())?;
    let mut found = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::statfs(name.as_ptr(), found.as_mut_ptr()) } != 0 {
        return Err(Error::last_os_error())
            .with_context(|| format!("asking how much is free for {}", folder.display()));
    }
    let found = unsafe { found.assume_init() };
    if found.f_bavail * u64::from(found.f_bsize) < needed {
        return Err(Error::from(ErrorKind::StorageFull).into());
    }
    Ok(())
}
