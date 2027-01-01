use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use mozaic_update::World;

fn main() -> ExitCode {
    mozaic_update::run(std::env::args().skip(1), world)
}

fn world(app: Option<PathBuf>) -> anyhow::Result<World> {
    let file = std::env::var_os("TEST_UPDATE_WORLD").context("TEST_UPDATE_WORLD isn't set")?;
    let mut world: World = serde_json::from_slice(&std::fs::read(file)?)?;
    world.app = app.unwrap_or(world.app);
    Ok(world)
}
