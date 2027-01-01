use std::fs::File;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::Context;

use crate::problem::Problem;
use crate::state;
use crate::tools::{enough_space, text};
use crate::world::World;

const AGENT: &str = "mozaic-update";
const SLOWEST: &str = "1024";
const CANT_WRITE: i32 = 23;
const CANT_CONTINUE: i32 = 33;

pub fn answer(world: &World, url: &str, deadline: Instant) -> anyhow::Result<Option<String>> {
    let left = deadline.saturating_duration_since(Instant::now());
    let output = curl(world)
        .args(["--max-time", &left.as_secs_f64().max(0.001).to_string()])
        .args(["--write-out", "\n%{http_code}", url])
        .output()
        .context("running curl")?;
    let said = String::from_utf8_lossy(&output.stdout);
    let (body, status) = said.rsplit_once('\n').unwrap_or_default();
    if status == "404" {
        return Ok(None);
    }
    if !output.status.success() {
        world.log(&format!("{url}: {}", text(&output.stderr)));
        return Err(Problem::other("Mozaic couldn't get an answer from GitHub.").into());
    }
    Ok(Some(body.to_owned()))
}

pub fn download(world: &World, url: &str, to: &Path, lock: &File) -> anyhow::Result<()> {
    let stall = world.limits.stall.as_secs().to_string();
    let output = curl(world)
        .args(["--connect-timeout", &stall])
        .args(["--speed-limit", SLOWEST, "--speed-time", &stall])
        .args(["--continue-at", "-", "--output"])
        .arg(to)
        .arg(url)
        .stdin(
            lock.try_clone()
                .context("sharing download.lock with curl")?,
        )
        .output()
        .context("running curl")?;
    if output.status.success() {
        return Ok(());
    }
    world.log(&format!("{url}: {}", text(&output.stderr)));
    match output.status.code() {
        Some(CANT_CONTINUE) => state::remove(to)?,
        Some(CANT_WRITE) => enough_space(&state::download(world), world.free_space)?,
        _ => {}
    }
    Err(Problem::other("The download didn't finish.").into())
}

fn curl(world: &World) -> Command {
    let mut command = Command::new("/usr/bin/curl");
    command
        .args(["--disable", "--silent", "--show-error", "--fail"])
        .args(["--location", "--user-agent", AGENT])
        .args(["--proto", &world.protocols])
        .args(["--proto-redir", &world.protocols]);
    command
}
