use std::time::Instant;

use semver::Version;
use serde::Deserialize;
use serde_json::Value;

use crate::problem::Problem;
use crate::world::World;
use crate::{checking, curl};

const FORMAT: u64 = 1;
const ARCH: &str = "arm64";
const SHA256_DIGITS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Prerelease,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    format: u64,
    pub version: Version,
    pub min_macos: String,
    arch: String,
    pub zip: Zip,
}

#[derive(Deserialize)]
pub struct Zip {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

pub struct Offer {
    pub version: Option<Version>,
    manifest: Value,
}

impl Channel {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "stable" => Some(Channel::Stable),
            "prerelease" => Some(Channel::Prerelease),
            _ => None,
        }
    }
}

impl Offer {
    fn read(manifest: &str) -> Self {
        let manifest: Value = serde_json::from_str(manifest).unwrap_or_default();
        let version = manifest["version"]
            .as_str()
            .and_then(|version| version.parse().ok());
        Offer { version, manifest }
    }

    pub fn manifest(self, world: &World) -> Result<Manifest, Problem> {
        serde_json::from_value(self.manifest)
            .ok()
            .filter(Manifest::fits)
            .ok_or_else(|| unreadable(world, self.version.as_ref()))
    }
}

impl Manifest {
    fn fits(&self) -> bool {
        self.format == FORMAT
            && self.arch == ARCH
            && checking::numbers(&self.min_macos).is_some()
            && self.zip.is_plain()
    }

    pub fn address(&self, world: &World) -> String {
        let tag = format!("v{}", self.version);
        format!("{}/{}", files_of(world, &tag), self.zip.name)
    }
}

impl Zip {
    fn is_plain(&self) -> bool {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-._+".contains(&byte);
        let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        self.name.bytes().all(plain)
            && self.name.ends_with(".zip")
            && self.sha256.len() == SHA256_DIGITS
            && self.sha256.bytes().all(digit)
    }
}

fn unreadable(world: &World, version: Option<&Version>) -> Problem {
    let page = version.map_or_else(
        || format!("{}/releases", world.repository),
        |version| world.page(version),
    );
    Problem::other(format!(
        "This version can't read the update. Download the new one from {page}."
    ))
}

pub fn offered(world: &World, channel: Channel) -> anyhow::Result<Option<Offer>> {
    let deadline = Instant::now() + world.limits.look;
    let address = match channel {
        Channel::Stable => format!("{}/releases/latest/download", world.repository),
        Channel::Prerelease => {
            let listed = format!("{}/releases?per_page=20", world.api);
            let Some(releases) = curl::answer(world, &listed, deadline)? else {
                return Ok(None);
            };
            let Some(highest) = highest(&serde_json::from_str::<Vec<Release>>(&releases)?) else {
                return Ok(None);
            };
            files_of(world, &format!("v{highest}"))
        }
    };
    let manifest = curl::answer(world, &format!("{address}/manifest.json"), deadline)?;
    Ok(manifest.as_deref().map(Offer::read))
}

fn files_of(world: &World, tag: &str) -> String {
    format!("{}/releases/download/{tag}", world.repository)
}

fn highest(releases: &[Release]) -> Option<Version> {
    releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| release.tag_name.strip_prefix('v')?.parse().ok())
        .max_by(Version::cmp_precedence)
}

pub fn is_higher(version: &Version, than: &Version) -> bool {
    version.cmp_precedence(than).is_gt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn a_version_is_offered_only_when_it_is_higher_on_either_channel() {
        for (installed, offered, higher) in [
            ("0.2.0-rc.1", "0.2.0", true),
            ("0.2.0-rc.2", "0.2.0-rc.10", true),
            ("0.2.1-rc.1", "0.2.0", false),
            ("0.2.0", "0.2.0-rc.3", false),
            ("0.2.0", "0.2.0", false),
            ("0.2.0+abc", "0.2.0+def", false),
            ("0.9.0", "0.10.0", true),
        ] {
            let found = is_higher(&version(offered), &version(installed));
            assert_eq!(found, higher, "{offered} over {installed}");
        }
    }

    #[test]
    fn the_highest_release_is_by_version_not_by_order() {
        let releases = |tags: &[&str]| -> Vec<Release> {
            tags.iter()
                .map(|tag| Release {
                    tag_name: (*tag).to_owned(),
                    draft: false,
                })
                .collect()
        };
        let found = highest(&releases(&[
            "v0.2.0-rc.9",
            "v0.2.0-rc.10",
            "v0.1.9",
            "0.9.0",
        ]));
        assert_eq!(found, Some(version("0.2.0-rc.10")));
        let found = highest(&releases(&["v0.2.0-rc.10", "v0.2.0"]));
        assert_eq!(found, Some(version("0.2.0")));
        assert_eq!(highest(&releases(&["nightly"])), None);
    }
}
