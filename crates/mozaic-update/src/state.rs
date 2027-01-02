use std::fs::{self, DirBuilder, File, Permissions, TryLockError};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;
use semver::Version;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::problem::Problem;
use crate::runs;
use crate::world::World;

pub const APP: &str = "Mozaic.app";

const FORMAT: u64 = 1;
const UPDATE_LOCK: &str = "update.lock";
const ONLY_YOURS: u32 = 0o700;
const TRIES_AGAIN: Duration = Duration::from_millis(20);

#[derive(Deserialize, Serialize)]
struct Saved<T> {
    format: u64,
    #[serde(flatten)]
    content: T,
}

pub enum Found<T> {
    Nothing,
    Unreadable,
    Read(T),
}

impl<T> Found<T> {
    pub fn readable(self) -> Option<T> {
        match self {
            Found::Read(content) => Some(content),
            Found::Nothing | Found::Unreadable => None,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Staged {
    version: Version,
}

#[derive(Default, Deserialize, Serialize)]
struct Skipped {
    versions: Vec<Skip>,
}

#[derive(Deserialize, Serialize)]
pub struct Skip {
    pub version: Version,
    pub why: Why,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    BadDownload,
    DidNotStart,
    WentBack,
}

impl Skip {
    pub fn of(version: &Version, why: Why) -> Self {
        Skip {
            version: version.clone(),
            why,
            sha256: None,
            problem: None,
        }
    }

    pub fn covers(&self, version: &Version, sha256: &str) -> bool {
        let same_bytes = self.sha256.as_deref() == Some(sha256);
        self.version == *version && (self.why != Why::BadDownload || same_bytes)
    }
}

pub fn versions(world: &World) -> PathBuf {
    world.folders.data.join("versions")
}

pub fn download(world: &World) -> PathBuf {
    versions(world).join("download")
}

fn staged_folder(world: &World) -> PathBuf {
    versions(world).join("staged")
}

pub fn staged_app(world: &World) -> PathBuf {
    staged_folder(world).join(APP)
}

pub fn forget_staged(world: &World) -> anyhow::Result<()> {
    remove(&staged_file(world))
}

fn staged_file(world: &World) -> PathBuf {
    staged_folder(world).join("staged.json")
}

fn skipped_file(world: &World) -> PathBuf {
    versions(world).join("skipped.json")
}

pub fn lock_download(world: &World) -> anyhow::Result<File> {
    lock(world, "download.lock", Duration::ZERO)
}

pub fn lock_for_a_run(world: &World) -> anyhow::Result<File> {
    lock(world, UPDATE_LOCK, world.limits.lock)
}

pub fn lock_between_runs(world: &World) -> anyhow::Result<File> {
    let lock = lock_for_a_run(world)?;
    if runs::update_file(world).exists() {
        return Err(Problem::updating().into());
    }
    Ok(lock)
}

pub fn is_updating(world: &World) -> bool {
    File::open(versions(world).join(UPDATE_LOCK))
        .is_ok_and(|lock| matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

fn lock(world: &World, name: &str, limit: Duration) -> anyhow::Result<File> {
    let folder = versions(world);
    make_yours(&folder)?;
    let path = folder.join(name);
    let file = File::options()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    let deadline = Instant::now() + limit;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(TRIES_AGAIN);
            }
            Err(TryLockError::WouldBlock) => return Err(Problem::updating().into()),
            Err(TryLockError::Error(error)) => {
                return Err(error).with_context(|| format!("locking {}", path.display()));
            }
        }
    }
}

pub fn make_yours(folder: &Path) -> anyhow::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(ONLY_YOURS)
        .create(folder)
        .and_then(|()| fs::set_permissions(folder, Permissions::from_mode(ONLY_YOURS)))
        .with_context(|| format!("making {}", folder.display()))
}

pub fn staged(world: &World) -> Option<Version> {
    match read::<Staged>(world, &staged_file(world)) {
        Found::Read(staged) => staged_app(world).is_dir().then_some(staged.version),
        Found::Nothing | Found::Unreadable => None,
    }
}

pub fn stage(world: &World, app: &Path, version: &Version) -> anyhow::Result<()> {
    unstage(world)?;
    let folder = staged_folder(world);
    make_yours(&folder)?;
    fs::rename(app, staged_app(world)).context("moving the checked app into staged")?;
    let version = version.clone();
    write(&staged_file(world), Staged { version })
}

pub fn unstage(world: &World) -> anyhow::Result<()> {
    forget_staged(world)?;
    remove(&staged_folder(world))
}

pub fn skips(world: &World) -> Vec<Skip> {
    match read::<Skipped>(world, &skipped_file(world)) {
        Found::Read(skipped) => skipped.versions,
        Found::Nothing | Found::Unreadable => Vec::new(),
    }
}

pub fn skip(world: &World, skip: Skip) -> anyhow::Result<()> {
    let mut versions = skips(world);
    versions.retain(|other| other.version != skip.version);
    versions.push(skip);
    write(&skipped_file(world), Skipped { versions })
}

pub fn stop_skipping(world: &World, version: &Version) -> anyhow::Result<()> {
    let mut versions = skips(world);
    versions.retain(|skip| skip.version != *version);
    write(&skipped_file(world), Skipped { versions })
}

pub fn has_unreadable_skips(world: &World) -> bool {
    let found = read::<Skipped>(world, &skipped_file(world));
    matches!(found, Found::Unreadable)
}

pub fn start_skips_again(world: &World) -> anyhow::Result<()> {
    write(&skipped_file(world), Skipped::default())
}

pub fn read<T: DeserializeOwned>(world: &World, path: &Path) -> Found<T> {
    let said = match fs::read(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Found::Nothing,
        Err(error) => error.to_string(),
        Ok(bytes) => match serde_json::from_slice::<Saved<T>>(&bytes) {
            Ok(saved) if saved.format <= FORMAT => return Found::Read(saved.content),
            Ok(saved) => format!("it has format {}", saved.format),
            Err(error) => error.to_string(),
        },
    };
    world.log(&format!("{} can't be read: {said}", path.display()));
    Found::Unreadable
}

pub fn write(path: &Path, content: impl Serialize) -> anyhow::Result<()> {
    let saved = Saved {
        format: FORMAT,
        content,
    };
    let text = serde_json::to_vec_pretty(&saved)?;
    let new = path.with_extension("json.new");
    File::create(&new)
        .and_then(|mut file| file.write_all(&text).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&new, path))
        .with_context(|| format!("writing {}", path.display()))
}

pub fn remove(path: &Path) -> anyhow::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("deleting {}", path.display()))
        }
        _ => Ok(()),
    }
}
