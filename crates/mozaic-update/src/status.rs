use std::path::PathBuf;

use semver::Version;
use serde::Serialize;

use crate::checking;
use crate::runs::{self, Outcome, PutAside, Step};
use crate::state::{self, Skip};
use crate::tools::day;
use crate::world::World;

#[derive(Serialize)]
pub struct Status {
    installed: Release,
    staged: Option<Release>,
    skipped: Vec<LeftAlone>,
    kept: Vec<Kept>,
    outcome: Option<Outcome>,
    step: Option<Step>,
    log: PathBuf,
}

#[derive(Serialize)]
struct Release {
    version: Version,
    page: String,
}

#[derive(Serialize)]
struct LeftAlone {
    page: String,
    #[serde(flatten)]
    skip: Skip,
}

#[derive(Serialize)]
struct Kept {
    #[serde(flatten)]
    aside: PutAside,
    #[serde(skip_serializing_if = "Option::is_none")]
    day: Option<String>,
}

fn with_day(aside: PutAside) -> anyhow::Result<Kept> {
    let day = aside.kept.as_ref().map(|kept| day(kept.at)).transpose()?;
    Ok(Kept { aside, day })
}

pub fn status(world: &World) -> anyhow::Result<Status> {
    let release = |version| Release {
        page: world.page(&version),
        version,
    };
    let skipped = state::skips(world).into_iter().map(|skip| LeftAlone {
        page: world.page(&skip.version),
        skip,
    });
    let step = runs::update(world).readable().map(|update| update.step);
    Ok(Status {
        installed: release(checking::version_of(&world.app)?),
        staged: state::staged(world).map(release),
        skipped: skipped.collect(),
        kept: runs::kept(world)
            .into_iter()
            .map(with_day)
            .collect::<anyhow::Result<_>>()?,
        outcome: runs::outcome(world).readable(),
        step,
        log: world.log_file(),
    })
}
