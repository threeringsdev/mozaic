use std::io::{Error, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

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

pub fn ran_within(command: &mut Command, limit: Duration) -> anyhow::Result<Option<Output>> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {}", command.get_program().display()))?;
    let pid = i32::try_from(child.id())?;
    let (ended, output) = mpsc::channel();
    std::thread::spawn(move || ended.send(child.wait_with_output()));
    if let Ok(output) = output.recv_timeout(limit) {
        return Ok(Some(output?));
    }
    unsafe { libc::kill(pid, libc::SIGKILL) };
    Ok(None)
}

pub fn in_own_session(command: &mut Command) -> &mut Command {
    let leads_a_session = || {
        if unsafe { libc::setsid() } == -1 {
            return Err(Error::last_os_error());
        }
        Ok(())
    };
    unsafe { command.pre_exec(leads_a_session) }
}

pub fn exchange(one: &Path, other: &Path) -> anyhow::Result<()> {
    let [from, to] = [one, other].map(|path| std::ffi::CString::new(path.as_os_str().as_bytes()));
    if unsafe { libc::renamex_np(from?.as_ptr(), to?.as_ptr(), libc::RENAME_SWAP) } == 0 {
        return Ok(());
    }
    Err(Error::last_os_error())
        .with_context(|| format!("exchanging {} and {}", one.display(), other.display()))
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

pub fn day(at: u64) -> anyhow::Result<String> {
    let said = ran(tool("/bin/date").args(["-r", &at.to_string(), "+%-d %B"]))?;
    Ok(text(&said.stdout))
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
