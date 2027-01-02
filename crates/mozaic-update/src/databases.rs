use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::state;
use crate::tools::{ran_within, text, tool};
use crate::world::World;

const DATABASES: [&str; 2] = ["log.sqlite", "content.sqlite"];
const SETTINGS: &str = "settings.toml";

fn files_of(database: &str) -> [String; 3] {
    ["", "-wal", "-shm"].map(|ending| format!("{database}{ending}"))
}

pub fn are_in(folder: &Path) -> bool {
    DATABASES
        .iter()
        .all(|database| folder.join(database).is_file())
}

pub fn save(world: &World, into: &Path) -> anyhow::Result<()> {
    let limit = Limit::starting_now(world);
    empty(into)?;
    state::remove(&into.join(SETTINGS))?;
    clone_all(&world.folders.data, into, &limit)?;
    clone_if_there(&settings(world), &into.join(SETTINGS), &limit)
}

pub fn put_in_place(world: &World, saved: &Path) -> anyhow::Result<()> {
    let limit = Limit::starting_now(world);
    let data = &world.folders.data;
    anyhow::ensure!(saved.is_dir(), "{} is missing", saved.display());
    empty(data)?;
    world.reaches("emptied");
    clone_all(saved, data, &limit)?;
    put_settings_in_place(world, saved)
}

fn files() -> impl DoubleEndedIterator<Item = String> {
    DATABASES.iter().flat_map(|database| files_of(database))
}

fn empty(folder: &Path) -> anyhow::Result<()> {
    files().try_for_each(|file| state::remove(&folder.join(file)))
}

fn clone_all(from: &Path, to: &Path, limit: &Limit) -> anyhow::Result<()> {
    files()
        .rev()
        .try_for_each(|file| clone_if_there(&from.join(&file), &to.join(&file), limit))
}

fn put_settings_in_place(world: &World, saved: &Path) -> anyhow::Result<()> {
    let (saved, current) = (saved.join(SETTINGS), settings(world));
    if !saved.exists() {
        return Ok(());
    }
    let wanted = fs::read(&saved).with_context(|| format!("reading {}", saved.display()))?;
    if fs::read(&current).is_ok_and(|found| found == wanted) {
        return Ok(());
    }
    fs::create_dir_all(&world.folders.config)
        .and_then(|()| fs::write(&current, wanted))
        .with_context(|| format!("writing {}", current.display()))
}

fn settings(world: &World) -> PathBuf {
    world.folders.config.join(SETTINGS)
}

struct Limit(Instant);

impl Limit {
    fn starting_now(world: &World) -> Self {
        Limit(Instant::now() + world.limits.copy)
    }

    fn left(&self) -> Duration {
        self.0.saturating_duration_since(Instant::now())
    }
}

fn clone_if_there(from: &Path, to: &Path, limit: &Limit) -> anyhow::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    let new = PathBuf::from(format!("{}.new", to.display()));
    state::remove(&new)?;
    let copied = ran_within(tool("/bin/cp").arg("-cp").arg(from).arg(&new), limit.left())?
        .with_context(|| format!("copying {} took too long", from.display()))?;
    anyhow::ensure!(copied.status.success(), "{}", text(&copied.stderr));
    fs::rename(&new, to).with_context(|| format!("writing {}", to.display()))
}
