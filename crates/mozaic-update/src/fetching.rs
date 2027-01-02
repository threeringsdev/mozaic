use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use semver::Version;
use serde::Serialize;

use crate::problem::Problem;
use crate::releases::{self, Channel, Manifest, is_higher};
use crate::state::{self, Skip, Why};
use crate::tools::enough_space;
use crate::world::World;
use crate::{archive, checking, curl};

#[derive(Debug, Serialize)]
pub struct Fetched {
    found: Option<Version>,
    staged: Option<Version>,
}

pub fn fetch(world: &World, channel: Channel, retry: bool) -> anyhow::Result<Fetched> {
    let downloading = state::lock_download(world)?;
    let installed = checking::version_of(&world.app)?;
    let offer = releases::offered(world, channel)?;
    tidy(world, &installed)?;
    let offer = offer.filter(|offer| {
        let version = offer.version.as_ref();
        version.is_none_or(|version| is_higher(version, &installed))
    });
    let Some(offer) = offer else {
        return Ok(Fetched {
            found: None,
            staged: state::staged(world),
        });
    };
    let manifest = offer.manifest(world)?;
    checking::check_macos(&manifest.version, &manifest.min_macos)?;
    if !is_left_alone(world, &manifest, retry)? {
        let zip = downloaded(world, &manifest, &downloading)?;
        check_and_stage(world, &manifest, &zip)?;
    }
    Ok(Fetched {
        staged: state::staged(world),
        found: Some(manifest.version),
    })
}

fn tidy(world: &World, installed: &Version) -> anyhow::Result<()> {
    let outdated =
        |world| state::staged(world).is_some_and(|staged| !is_higher(&staged, installed));
    let unreadable = state::has_unreadable_skips(world);
    if !unreadable && !outdated(world) {
        return Ok(());
    }
    let _between_runs = state::lock_between_runs(world)?;
    if unreadable {
        state::start_skips_again(world)?;
    }
    if outdated(world) {
        state::unstage(world)?;
    }
    Ok(())
}

fn is_left_alone(world: &World, manifest: &Manifest, retry: bool) -> anyhow::Result<bool> {
    let version = &manifest.version;
    if state::staged(world).as_ref() == Some(version) {
        return Ok(true);
    }
    if !is_skipped(world, manifest) {
        return Ok(false);
    }
    if retry {
        let _between_runs = state::lock_between_runs(world)?;
        state::stop_skipping(world, version)?;
    }
    Ok(!retry)
}

fn is_skipped(world: &World, Manifest { version, zip, .. }: &Manifest) -> bool {
    let skips = state::skips(world);
    skips.iter().any(|skip| skip.covers(version, &zip.sha256))
}

fn downloaded(world: &World, manifest: &Manifest, lock: &fs::File) -> anyhow::Result<PathBuf> {
    let folder = state::download(world);
    let name = format!("{}.zip", manifest.zip.sha256);
    fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
    keep_only(&folder, &name)?;
    let file = folder.join(name);
    let have = fs::metadata(&file).map_or(0, |found| found.len());
    if have < manifest.zip.bytes {
        curl::download(world, &manifest.address(world), &file, lock)?;
    }
    Ok(file)
}

fn keep_only(folder: &Path, name: &str) -> anyhow::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_name() != name {
            state::remove(&entry.path())?;
        }
    }
    Ok(())
}

fn check_and_stage(world: &World, manifest: &Manifest, file: &Path) -> anyhow::Result<()> {
    let Manifest { version, zip, .. } = manifest;
    let folder = state::download(world);
    let unpacked = folder.join("unpacked");
    let checked = archive::unpack(world, file, zip, &unpacked)
        .and_then(|app| checking::check(world, &app, version).map(|()| app));
    let problem = match checked {
        Ok(app) => {
            let _between_runs = state::lock_between_runs(world)?;
            if !is_skipped(world, manifest) {
                state::stage(world, &app, version)?;
            }
            return state::remove(&folder);
        }
        Err(error) => error.downcast::<Problem>()?,
    };
    state::remove(&unpacked)?;
    enough_space(&folder, world.free_space).with_context(|| problem.sentence.clone())?;
    let _between_runs = state::lock_between_runs(world)?;
    if is_skipped(world, manifest) {
        return state::remove(&folder);
    }
    state::skip(
        world,
        Skip {
            sha256: Some(zip.sha256.clone()),
            problem: Some(problem.sentence.clone()),
            ..Skip::of(version, Why::BadDownload)
        },
    )?;
    state::remove(&folder)?;
    Err(problem.into())
}
