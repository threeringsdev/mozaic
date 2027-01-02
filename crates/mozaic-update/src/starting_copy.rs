use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde_json::Value;

use crate::problem::Problem;
use crate::runs;
use crate::state::{self, versions};
use crate::tools::{in_own_session, ran, tool};
use crate::world::World;

pub fn hand_over(world: &World, work: &[&str]) -> anyhow::Result<Value> {
    let (copy, work) = match copy_that_was_cut_off(world)? {
        Some(copy) => (copy, &["resume"][..]),
        None => (own_copy(world)?, work),
    };
    let log = world.open_log()?;
    let started = in_own_session(&mut Command::new(&copy))
        .arg("run")
        .args(work)
        .args(places(world))
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log)
        .spawn();
    let mut started = match started {
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(Problem::updating().into()),
        started => started.with_context(|| format!("starting {}", copy.display()))?,
    };
    let mut line = String::new();
    if let Some(said) = started.stdout.take() {
        BufReader::new(said).read_line(&mut line)?;
    }
    if line.is_empty() && !copy.exists() {
        return Err(Problem::updating().into());
    }
    serde_json::from_str(&line).map_err(|_| {
        let log = world.log_file();
        let sentence = format!("The update helper stopped. Its log is {}.", log.display());
        Problem::other(sentence).into()
    })
}

fn places(world: &World) -> Vec<OsString> {
    let folders = &world.folders;
    [
        ("--app", &world.app),
        ("--data", &folders.data),
        ("--config", &folders.config),
        ("--cache", &folders.cache),
    ]
    .into_iter()
    .flat_map(|(name, folder)| [name.into(), folder.clone().into_os_string()])
    .collect()
}

fn copy_that_was_cut_off(world: &World) -> anyhow::Result<Option<PathBuf>> {
    let Some(update) = runs::update(world).readable() else {
        return Ok(None);
    };
    let copy = helpers(world).join(&update.helper);
    let is_a_plain_name = Path::new(&update.helper).file_name() == Some(update.helper.as_ref());
    if !is_a_plain_name || !copy.is_file() {
        return Ok(None);
    }
    let signature = ran(tool("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(format!("-R={}", world.helper_requirement))
        .arg(&copy))?;
    Ok(signature.status.success().then_some(copy))
}

fn own_copy(world: &World) -> anyhow::Result<PathBuf> {
    let folder = helpers(world);
    state::make_yours(&folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros();
    let copy = folder.join(format!("mozaic-update-{now}-{}", std::process::id()));
    fs::copy(std::env::current_exe()?, &copy)
        .with_context(|| format!("copying the helper to {}", copy.display()))?;
    Ok(copy)
}

fn helpers(world: &World) -> PathBuf {
    versions(world).join("helper")
}

pub fn own_name() -> anyhow::Result<String> {
    let program = std::env::current_exe()?;
    let name = program.file_name().context("this program has no name")?;
    Ok(name.to_string_lossy().into_owned())
}

pub fn delete_others(world: &World) -> anyhow::Result<()> {
    let own = own_name()?;
    for entry in fs::read_dir(helpers(world)).into_iter().flatten() {
        let entry = entry?;
        if entry.file_name() != *own {
            state::remove(&entry.path())?;
        }
    }
    Ok(())
}

pub fn say(world: &World, line: &Value) {
    let mut said = std::io::stdout().lock();
    let all = writeln!(said, "{line}")
        .and_then(|()| said.flush())
        .and_then(|()| world.open_log())
        .and_then(|log| print_into(&log));
    if let Err(error) = all {
        world.log(&format!("passing on `{line}`: {error}"));
    }
}

fn print_into(log: &File) -> std::io::Result<()> {
    if unsafe { libc::dup2(log.as_raw_fd(), libc::STDOUT_FILENO) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
