use std::ffi::{CString, OsStr};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use semver::Version;

use crate::problem::Problem;
use crate::releases::is_higher;
use crate::runs::Source;
use crate::state::versions;
use crate::tools::enough_space;
use crate::world::World;
use crate::{checking, daemon, going_back, processes, quiet, state};

pub enum Wanted {
    Staged { when_quiet: bool },
    Kept(Option<String>),
}

pub struct Passed {
    pub source: Source,
    pub from: Version,
    pub to: Version,
    pub has_window: bool,
}

pub fn check(world: &World, wanted: &Wanted) -> anyhow::Result<Passed> {
    check_place(world)?;
    let from = checking::version_of(&world.app)?;
    let (source, to) = found(world, wanted, &from)?;
    let when_quiet = matches!(wanted, Wanted::Staged { when_quiet: true });
    check_daemon(world, &from, when_quiet)?;
    checking::check(world, &source.app(world), &to)?;
    let windows = processes::windows(world)?;
    if windows.of_others {
        return Err(Problem::other("Someone else on this Mac has Mozaic open.").into());
    }
    enough_space(&versions(world), world.free_space)?;
    Ok(Passed {
        source,
        from,
        to,
        has_window: !windows.yours.is_empty(),
    })
}

fn found(world: &World, wanted: &Wanted, from: &Version) -> Result<(Source, Version), Problem> {
    match wanted {
        Wanted::Staged { .. } => state::staged(world)
            .filter(|staged| is_higher(staged, from))
            .map(|staged| (Source::Staged, staged))
            .ok_or_else(|| Problem::other("There's no new version to install.")),
        Wanted::Kept(id) => {
            let earlier = going_back::earlier(world, id.as_deref())?;
            Ok((Source::Kept { kept: earlier.id }, earlier.version))
        }
    }
}

fn check_place(world: &World) -> Result<(), Problem> {
    let (app, versions) = (&world.app, versions(world));
    let disk = |path: &Path| fs::metadata(path).ok().map(|found| found.dev());
    let is_an_app = fs::symlink_metadata(app).is_ok_and(|found| found.is_dir())
        && app.extension() == Some(OsStr::new("app"));
    if !is_an_app || is_moved_by_macos(app) || disk(app) != disk(&versions) {
        let sentence = "Move Mozaic to your Applications folder, then try again.";
        return Err(Problem::other(sentence));
    }
    if !can_be_changed(app) || !app.parent().is_some_and(can_be_changed) {
        return Err(Problem::other(
            "You can't change the folder Mozaic is in. Ask an administrator to install the new version.",
        ));
    }
    Ok(())
}

fn is_moved_by_macos(app: &Path) -> bool {
    app.components()
        .any(|folder| folder.as_os_str() == "AppTranslocation")
}

fn can_be_changed(folder: &Path) -> bool {
    CString::new(folder.as_os_str().as_bytes())
        .is_ok_and(|folder| unsafe { libc::access(folder.as_ptr(), libc::W_OK) } == 0)
}

fn check_daemon(world: &World, installed: &Version, when_quiet: bool) -> anyhow::Result<()> {
    let found = daemon::holder(world)?;
    let asked = found.map(|holder| (holder.origin, daemon::says(world)));
    daemon::may_be_stopped(asked, installed)?;
    if when_quiet && found.is_some() && !quiet::is_quiet(world)? {
        return Err(Problem::busy("Claude is in the middle of something.").into());
    }
    Ok(())
}
