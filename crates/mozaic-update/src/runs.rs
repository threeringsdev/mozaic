use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use semver::Version;
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;

use crate::state::{self, APP, Found, versions};
use crate::world::World;

const ABOUT: &str = "kept.json";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Run {
    Apply,
    GoBack,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "run", rename_all = "kebab-case")]
pub enum Source {
    #[serde(rename = "apply")]
    Staged,
    #[serde(rename = "go-back")]
    Kept {
        #[serde(deserialize_with = "plain_name")]
        kept: String,
    },
}

impl Source {
    pub fn run(&self) -> Run {
        match self {
            Source::Staged => Run::Apply,
            Source::Kept { .. } => Run::GoBack,
        }
    }

    pub fn app(&self, world: &World) -> PathBuf {
        match self {
            Source::Staged => state::staged_app(world),
            Source::Kept { kept } => kept_version(world, kept).join(APP),
        }
    }
}

fn plain_name<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    let name = String::deserialize(from)?;
    if Path::new(&name).file_name() == Some(name.as_ref()) {
        Ok(name)
    } else {
        Err(D::Error::custom(format!("`{name}` isn't a plain name")))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Quitting,
    BackingUp,
    Swapping,
    Starting,
    Answered,
    RollingBack,
    Restored,
}

impl Step {
    pub fn name(self) -> String {
        json!(self).as_str().unwrap_or_default().to_owned()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Started {
    pub pid: i32,
    pub at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    #[serde(flatten)]
    pub source: Source,
    pub helper: String,
    pub app: PathBuf,
    pub from: Version,
    pub to: Version,
    pub step: Step,
    pub reopen: bool,
    pub only_turned_away: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon: Option<Started>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default)]
    pub replaces_data: bool,
    #[serde(default)]
    pub leaves_data: bool,
}

impl Update {
    pub fn name_of_new(&self) -> String {
        match self.source {
            Source::Staged => "The new version".to_owned(),
            Source::Kept { .. } => format!("Mozaic {}", self.to),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ending {
    Applied,
    WentBack,
    NotApplied,
    RolledBack,
    RollbackIncomplete,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Outcome {
    pub id: String,
    pub run: Run,
    pub kind: Ending,
    #[serde(default)]
    pub from: Option<Version>,
    #[serde(default)]
    pub to: Option<Version>,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub kept: Option<String>,
    pub at: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Maker {
    Update,
    GoBack,
    RollbackIncomplete,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub made_by: Maker,
    #[serde(default)]
    pub version: Option<Version>,
    pub bytes: u64,
    pub at: u64,
}

#[derive(Serialize)]
pub struct PutAside {
    pub id: String,
    pub folder: PathBuf,
    #[serde(flatten)]
    pub kept: Option<Kept>,
}

pub fn update_file(world: &World) -> PathBuf {
    versions(world).join("update.json")
}

fn outcome_file(world: &World) -> PathBuf {
    versions(world).join("outcome.json")
}

fn kept_folder(world: &World) -> PathBuf {
    versions(world).join("kept")
}

pub fn kept_version(world: &World, id: &str) -> PathBuf {
    kept_folder(world).join(id)
}

pub fn update(world: &World) -> Found<Update> {
    state::read(world, &update_file(world))
}

pub fn outcome(world: &World) -> Found<Outcome> {
    state::read(world, &outcome_file(world))
}

pub fn kept(world: &World) -> Vec<PutAside> {
    let mut found: Vec<PutAside> = fs::read_dir(kept_folder(world))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| PutAside {
            id: entry.file_name().to_string_lossy().into_owned(),
            kept: state::read(world, &entry.path().join(ABOUT)).readable(),
            folder: entry.path(),
        })
        .collect();
    found.sort_by(|one, other| one.id.cmp(&other.id));
    found
}

pub fn write_update(world: &World, update: &Update) -> anyhow::Result<()> {
    state::write(&update_file(world), update)
}

pub fn finish(
    world: &World,
    update: &Update,
    kind: Ending,
    why: Option<String>,
    kept: Option<String>,
) -> anyhow::Result<()> {
    let versions = Some((&update.from, &update.to));
    tell(world, update.source.run(), versions, kind, why, kept)?;
    world.reaches("told");
    state::remove(&update_file(world))
}

pub fn tell(
    world: &World,
    run: Run,
    versions: Option<(&Version, &Version)>,
    kind: Ending,
    why: Option<String>,
    kept: Option<String>,
) -> anyhow::Result<()> {
    let at = world.now();
    let outcome = Outcome {
        id: format!("{at}-{}", std::process::id()),
        run,
        kind,
        from: versions.map(|(from, _)| from.clone()),
        to: versions.map(|(_, to)| to.clone()),
        why,
        kept,
        at,
    };
    state::write(&outcome_file(world), outcome)
}

pub fn set_update_aside(world: &World) -> anyhow::Result<()> {
    let aside = versions(world).join("update.unreadable.json");
    fs::rename(update_file(world), aside).context("setting update.json aside")
}

pub fn undo(world: &World) -> PathBuf {
    versions(world).join("undo")
}

pub fn undo_app(world: &World) -> PathBuf {
    undo(world).join(APP)
}

pub fn start_undo(world: &World) -> anyhow::Result<PathBuf> {
    remove_undo(world)?;
    let undo = undo(world);
    state::make_yours(&undo)?;
    Ok(undo)
}

pub fn has_undo(world: &World) -> bool {
    undo(world).exists()
}

pub fn undo_is_empty(world: &World) -> bool {
    fs::read_dir(undo(world)).map_or(true, |mut undo| undo.next().is_none())
}

pub fn remove_undo(world: &World) -> anyhow::Result<()> {
    state::remove(&undo(world))
}

pub fn last_put_aside(world: &World) -> Option<String> {
    let unfinished = |aside: &PutAside| {
        let kept = aside.kept.as_ref()?;
        (kept.made_by == Maker::RollbackIncomplete).then_some(kept.at)
    };
    kept(world)
        .into_iter()
        .filter_map(|aside| Some((unfinished(&aside)?, aside.id)))
        .max()
        .map(|(_, id)| id)
}

pub fn forget(world: &World, id: &str) -> anyhow::Result<()> {
    let folder = kept_version(world, id);
    state::remove(&folder.join(ABOUT))?;
    state::remove(&folder)
}

pub fn forget_kept_by_updates(world: &World) -> anyhow::Result<()> {
    let by_an_update =
        |aside: &PutAside| matches!(&aside.kept, Some(kept) if kept.made_by == Maker::Update);
    for aside in kept(world).iter().filter(|aside| by_an_update(aside)) {
        forget(world, &aside.id)?;
    }
    Ok(())
}

pub fn keep_undo(
    world: &World,
    made_by: Maker,
    version: Option<&Version>,
) -> anyhow::Result<String> {
    let (undo, at) = (undo(world), world.now());
    let id = version.map_or_else(
        || format!("unknown-{at}"),
        |version| format!("{version}-{at}"),
    );
    let kept = Kept {
        made_by,
        version: version.cloned(),
        bytes: bytes_in(&undo)?,
        at,
    };
    state::write(&undo.join(ABOUT), kept)?;
    let folder = kept_folder(world);
    state::make_yours(&folder)?;
    fs::rename(&undo, kept_version(world, &id)).context("keeping the undo folder")?;
    Ok(id)
}

fn bytes_in(folder: &Path) -> anyhow::Result<u64> {
    let mut bytes = 0;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let found = entry.metadata()?;
        bytes += if found.is_dir() {
            bytes_in(&entry.path())?
        } else {
            found.len()
        };
    }
    Ok(bytes)
}
