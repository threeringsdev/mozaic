use std::fs;
use std::path::PathBuf;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::state::{self, Found, versions};
use crate::world::World;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Run {
    Apply,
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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Started {
    pub pid: i32,
    pub at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub run: Run,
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
    pub leaves_data: bool,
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
            kept: state::read(world, &entry.path().join("kept.json")).readable(),
            folder: entry.path(),
        })
        .collect();
    found.sort_by(|one, other| one.id.cmp(&other.id));
    found
}
