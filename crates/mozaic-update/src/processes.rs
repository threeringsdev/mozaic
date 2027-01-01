use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;
use libproc::libproc::bsd_info::BSDInfo;
use libproc::libproc::proc_pid::pidinfo;

use crate::runs::Started;
use crate::tools::{ran, text, tool};
use crate::world::World;

pub const LOOKS_AGAIN: Duration = Duration::from_millis(100);

const WINDOW: &str = "Contents/MacOS/Mozaic";

struct Listed {
    user: u32,
    pid: i32,
    program: PathBuf,
}

pub struct Windows {
    pub yours: Vec<Started>,
    pub of_others: bool,
}

pub fn started(pid: i32) -> Option<Started> {
    let info = pidinfo::<BSDInfo>(pid, 0).ok()?;
    Some(Started {
        pid,
        at: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
    })
}

pub fn is_running(process: Started) -> bool {
    started(process.pid) == Some(process)
}

pub fn program_of(pid: i32) -> anyhow::Result<Option<PathBuf>> {
    let output = ran(tool("/bin/ps").args(["-ww", "-o", "comm=", "-p", &pid.to_string()]))?;
    let program = text(&output.stdout);
    Ok((!program.is_empty()).then(|| program.into()))
}

pub fn windows(world: &World) -> anyhow::Result<Windows> {
    let output = ran(tool("/bin/ps").args(["-axww", "-o", "uid=,pid=,comm="]))?;
    anyhow::ensure!(output.status.success(), "ps: {}", text(&output.stderr));
    let window = resolved(&world.app).join(WINDOW);
    let you = unsafe { libc::getuid() };
    let (yours, others): (Vec<Listed>, Vec<Listed>) = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(listed)
        .filter(|found| found.program.ends_with(WINDOW) && resolved(&found.program) == window)
        .partition(|found| found.user == you);
    Ok(Windows {
        yours: yours
            .iter()
            .filter_map(|found| started(found.pid))
            .collect(),
        of_others: !others.is_empty(),
    })
}

fn listed(line: &str) -> Option<Listed> {
    let (user, rest) = line.trim_start().split_once(' ')?;
    let (pid, program) = rest.trim_start().split_once(' ')?;
    Some(Listed {
        user: user.parse().ok()?,
        pid: pid.parse().ok()?,
        program: program.trim().into(),
    })
}

pub fn end(process: Started, signal: i32) -> anyhow::Result<()> {
    if !is_running(process) || unsafe { libc::kill(process.pid, signal) } == 0 {
        return Ok(());
    }
    let error = Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(error).with_context(|| format!("stopping process {}", process.pid))
}

pub fn are_gone(processes: &[Started], limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while processes.iter().copied().any(is_running) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

pub fn resolved(path: &Path) -> PathBuf {
    match (path.canonicalize(), path.parent(), path.file_name()) {
        (Ok(found), ..) => found,
        (Err(error), Some(folder), Some(name)) if error.kind() == ErrorKind::NotFound => {
            resolved(folder).join(name)
        }
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_compared_without_its_links_also_when_its_file_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().canonicalize().unwrap();
        std::fs::create_dir(real.join("Mozaic.app")).unwrap();
        std::os::unix::fs::symlink(real.join("Mozaic.app"), real.join("link")).unwrap();
        for end in ["", "Contents/gone"] {
            assert_eq!(
                resolved(&real.join("link").join(end)),
                real.join("Mozaic.app").join(end)
            );
        }
    }

    #[test]
    fn a_line_of_ps_is_read_with_spaces_in_its_path() {
        let found =
            listed("  501  8123 /Users/you/My Apps/Mozaic.app/Contents/MacOS/Mozaic").unwrap();
        assert_eq!((found.user, found.pid), (501, 8123));
        assert_eq!(
            found.program,
            Path::new("/Users/you/My Apps/Mozaic.app/Contents/MacOS/Mozaic")
        );
        assert!(listed("").is_none());
    }

    #[test]
    fn another_process_with_the_same_number_isnt_the_one_that_was_started() {
        let this = started(i32::try_from(std::process::id()).unwrap()).unwrap();
        assert!(is_running(this));
        let earlier = Started {
            at: this.at - 1,
            ..this
        };
        assert!(!is_running(earlier));
        end(earlier, libc::SIGKILL).unwrap();
    }
}
