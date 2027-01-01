use std::path::Path;

use anyhow::Context;
use semver::Version;

use crate::problem::Problem;
use crate::tools::{ran, ran_within, text, tool};
use crate::world::World;

pub fn check(world: &World, app: &Path, expected: &Version) -> anyhow::Result<()> {
    let signature = ran_within(
        tool("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(format!("-R={}", world.requirement))
            .arg(app),
        world.limits.check,
    )?
    .with_context(|| format!("checking {} took too long", app.display()))?;
    if !signature.status.success() {
        world.log(&text(&signature.stderr));
        let sentence = "The update isn't signed by Mozaic's developer, so it wasn't installed.";
        return Err(Problem::other(sentence).into());
    }
    let found = plist_value(app, "CFBundleShortVersionString")?;
    if found != expected.to_string() {
        world.log(&format!("the app says it is {found}, not {expected}"));
        return Err(Problem::mismatch().into());
    }
    check_macos(expected, &plist_value(app, "LSMinimumSystemVersion")?)
}

pub fn check_macos(version: &Version, needed: &str) -> anyhow::Result<()> {
    let output = ran(tool("/usr/bin/sw_vers").arg("-productVersion"))?;
    let here = text(&output.stdout);
    let here = numbers(&here).with_context(|| format!("macOS says it is `{here}`"))?;
    let wanted = numbers(needed).with_context(|| format!("`{needed}` isn't a macOS version"))?;
    if here >= wanted {
        return Ok(());
    }
    Err(Problem::other(format!(
        "Mozaic {version} needs macOS {} or newer.",
        needed.trim_end_matches(".0")
    ))
    .into())
}

pub fn numbers(version: &str) -> Option<Vec<u32>> {
    let mut numbers = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u32>>>()?;
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(numbers)
}

pub fn version_of(app: &Path) -> anyhow::Result<Version> {
    let version = plist_value(app, "CFBundleShortVersionString")?;
    version
        .parse()
        .with_context(|| format!("{} says it is version `{version}`", app.display()))
}

fn plist_value(app: &Path, key: &str) -> anyhow::Result<String> {
    let info = app.join("Contents/Info.plist");
    let output = ran(tool("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(&info))?;
    let said = text(&output.stdout);
    anyhow::ensure!(
        output.status.success(),
        "reading {key} in {}: {said}",
        info.display()
    );
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_versions_compare_by_number() {
        assert!(numbers("14.0") > numbers("13.7.1"));
        assert!(numbers("26.1") > numbers("15.7"));
        assert_eq!(numbers("14"), numbers("14.0"));
        assert_eq!(numbers("soon"), None);
        assert_eq!(numbers(""), None);
    }
}
