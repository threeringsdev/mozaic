use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context;
use semver::Version;

use crate::environment::with_own_environment;
use crate::problem::Problem;
use crate::processes::{is_running, program_of, resolved, started};
use crate::releases::is_higher;
use crate::runs::Started;
use crate::tools::{in_own_session, ran_within, text};
use crate::world::{World, appending_to};

pub const ALREADY_RUNNING: i32 = 75;

const IN_AN_APP: &str = ".app/Contents/Resources/sdk/target/release/mozaicd";
const VERSION_HEADER: &str = "x-mozaic-version";
const ASKS: &[u8] = b"GET / HTTP/1.1\r\n\
    host: mozaicd\r\n\
    connection: Upgrade\r\n\
    upgrade: websocket\r\n\
    sec-websocket-version: 13\r\n\
    sec-websocket-key: bW96YWljLXVwZGF0ZS4uLg==\r\n\r\n";
const LONGEST_ANSWER: usize = 16 * 1024;
const SETTLES_WITHIN: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    ThisApp,
    AnotherApp,
    Elsewhere,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Version(String),
    NoVersion,
    Nothing,
}

impl Said {
    pub fn is(&self, version: &Version) -> bool {
        let Said::Version(said) = self else {
            return false;
        };
        said.parse::<Version>()
            .is_ok_and(|said| said.cmp_precedence(version).is_eq())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Holder {
    pub process: Started,
    pub origin: Origin,
}

pub fn may_be_stopped(found: Option<(Origin, Said)>, installed: &Version) -> Result<(), Problem> {
    let Some((origin, said)) = found else {
        return Ok(());
    };
    let another = || {
        Problem::other(
            "Another Mozaic is running on this data. Stop it with mozaic stop, then try again.",
        )
    };
    match (origin, said) {
        (Origin::Elsewhere, _) => Err(another()),
        (_, Said::Nothing) => Err(Problem::busy("Mozaic is still starting.")),
        (_, Said::NoVersion) => Ok(()),
        (_, Said::Version(version)) => match version.parse::<Version>() {
            Ok(version) if !is_higher(&version, installed) => Ok(()),
            _ => Err(another()),
        },
    }
}

pub fn holder(world: &World) -> anyhow::Result<Option<Holder>> {
    let settled_by = Instant::now() + SETTLES_WITHIN;
    loop {
        let mut pids = holding(world, &lock_file(world))?;
        if pids.is_empty() {
            pids = holding(world, &socket(world))?;
        }
        if pids.len() < 2 || Instant::now() >= settled_by {
            return first_to_mind(world, &pids);
        }
        std::thread::sleep(world.limits.looks);
    }
}

fn first_to_mind(world: &World, pids: &[i32]) -> anyhow::Result<Option<Holder>> {
    let mut found = None;
    for &pid in pids {
        let Some(process) = started(pid) else {
            continue;
        };
        let origin = program_of(pid)?.map_or(Origin::Elsewhere, |program| origin(world, &program));
        if !is_running(process) {
            continue;
        }
        if found.is_none() || origin == Origin::Elsewhere {
            found = Some(Holder { process, origin });
        }
    }
    Ok(found)
}

fn origin(world: &World, program: &Path) -> Origin {
    if resolved(program) == resolved(&world.program("mozaicd")) {
        Origin::ThisApp
    } else if program.is_absolute() && program.to_string_lossy().ends_with(IN_AN_APP) {
        Origin::AnotherApp
    } else {
        Origin::Elsewhere
    }
}

fn holding(world: &World, file: &Path) -> anyhow::Result<Vec<i32>> {
    let mut lsof = Command::new("/usr/sbin/lsof");
    lsof.env_clear()
        .args(["-O", "-n", "-P", "-w", "-t", "--"])
        .arg(file);
    let output = ran_within(&mut lsof, world.limits.check)?.context("lsof took too long")?;
    let this = i32::try_from(std::process::id())?;
    Ok(text(&output.stdout)
        .lines()
        .filter_map(|pid| pid.parse().ok())
        .filter(|pid| *pid != this)
        .collect())
}

pub fn says(world: &World) -> Said {
    headers(world).map_or(Said::Nothing, |headers| version_in(&headers))
}

fn headers(world: &World) -> Option<String> {
    let deadline = Instant::now() + world.limits.says;
    let mut daemon = UnixStream::connect(socket(world)).ok()?;
    daemon.set_write_timeout(Some(world.limits.says)).ok()?;
    daemon.set_read_timeout(Some(world.limits.says)).ok()?;
    daemon.write_all(ASKS).ok()?;
    let (mut said, mut part) = (Vec::new(), [0; 1024]);
    while !said.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = daemon.read(&mut part).ok().filter(|read| *read > 0)?;
        said.extend_from_slice(&part[..read]);
        if said.len() > LONGEST_ANSWER || Instant::now() > deadline {
            return None;
        }
    }
    Some(String::from_utf8_lossy(&said).into_owned())
}

fn version_in(headers: &str) -> Said {
    let mut lines = headers.split("\r\n").take_while(|line| !line.is_empty());
    let upgraded = lines
        .next()
        .is_some_and(|status| status.split(' ').nth(1) == Some("101"));
    if !upgraded {
        return Said::Nothing;
    }
    lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case(VERSION_HEADER))
        .map_or(Said::NoVersion, |(_, version)| {
            Said::Version(version.trim().to_owned())
        })
}

pub fn take_lock(world: &World) -> anyhow::Result<Option<File>> {
    let path = lock_file(world);
    let file = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => {
            let is_in_use = !holding(world, &socket(world))?.is_empty();
            Ok((!is_in_use).then_some(file))
        }
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("locking {}", path.display()))
        }
    }
}

pub fn start(world: &World) -> anyhow::Result<Child> {
    let program = world.program("mozaicd");
    let log = world.home.join("Library/Logs/Mozaic/mozaicd.log");
    let log = appending_to(&log).with_context(|| format!("opening {}", log.display()))?;
    let mut daemon = Command::new(&program);
    with_own_environment(world, &mut daemon);
    in_own_session(&mut daemon)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .with_context(|| format!("starting {}", program.display()))
}

fn lock_file(world: &World) -> PathBuf {
    world.folders.data.join("daemon.lock")
}

fn socket(world: &World) -> PathBuf {
    world.folders.data.join("mozaicd.sock")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Kind;

    fn refused(origin: Origin, said: Said) -> Option<Kind> {
        let installed = Version::new(0, 2, 1);
        may_be_stopped(Some((origin, said)), &installed)
            .err()
            .map(|problem| problem.kind)
    }

    #[test]
    fn only_an_apps_daemon_no_newer_than_the_installed_app_may_be_stopped() {
        assert!(may_be_stopped(None, &Version::new(0, 2, 1)).is_ok());
        let version = |version: &str| Said::Version(version.to_owned());
        for origin in [Origin::ThisApp, Origin::AnotherApp] {
            for (said, kind) in [
                (version("0.2.1+abc"), None),
                (version("0.2.1-rc.1"), None),
                (version("0.1.0"), None),
                (Said::NoVersion, None),
                (version("0.2.2-rc.1"), Some(Kind::Other)),
                (version("banana"), Some(Kind::Other)),
                (Said::Nothing, Some(Kind::Busy)),
            ] {
                assert_eq!(refused(origin, said.clone()), kind, "{said:?}");
            }
        }
        for said in [version("0.1.0"), Said::NoVersion, Said::Nothing] {
            assert_eq!(refused(Origin::Elsewhere, said), Some(Kind::Other));
        }
    }

    #[test]
    fn a_daemon_has_a_version_whatever_build_it_says() {
        let said = |version: &str| Said::Version(version.to_owned());
        let version = "0.2.1-rc.1+abc".parse().unwrap();
        assert!(said("0.2.1-rc.1+def").is(&version));
        assert!(!said("0.2.1+abc").is(&version));
        assert!(!said("").is(&version));
        assert!(!Said::NoVersion.is(&version));
    }

    #[test]
    fn a_daemon_is_told_by_the_path_it_was_started_by() {
        let world = World::for_tests();
        let origin = |program: &str| origin(&world, program.as_ref());
        let inside = "Contents/Resources/sdk/target/release/mozaicd";
        assert_eq!(
            origin(&format!("/Applications/Mozaic.app/{inside}")),
            Origin::ThisApp
        );
        assert_eq!(
            origin(&format!("/Volumes/Mozaic/Mozaic.app/{inside}")),
            Origin::AnotherApp
        );
        assert_eq!(origin(&format!("Mozaic.app/{inside}")), Origin::Elsewhere);
        assert_eq!(origin("/repo/target/release/mozaicd"), Origin::Elsewhere);
        assert_eq!(origin("(mozaicd)"), Origin::Elsewhere);
    }

    #[test]
    fn the_version_is_read_from_the_answers_headers() {
        let upgraded = "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\n";
        assert_eq!(
            version_in(&format!("{upgraded}X-Mozaic-Version:  0.2.1+abc \r\n\r\n")),
            Said::Version("0.2.1+abc".to_owned())
        );
        assert_eq!(version_in(&format!("{upgraded}\r\n")), Said::NoVersion);
        let in_a_body = format!("{upgraded}\r\nx-mozaic-version: 9.9.9\r\n");
        assert_eq!(version_in(&in_a_body), Said::NoVersion);
        assert_eq!(
            version_in("HTTP/1.1 400 Bad Request\r\n\r\n"),
            Said::Nothing
        );
    }
}
