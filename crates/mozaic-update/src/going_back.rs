use std::io::IsTerminal;

use semver::Version;
use serde_json::{Value, json};

use crate::problem::Problem;
use crate::runs::{self, Maker, PutAside};
use crate::starting_copy::hand_over;
use crate::state::{self, APP};
use crate::tools::{ran, text, tool};
use crate::world::World;
use crate::{checking, databases};

pub struct Earlier {
    pub id: String,
    pub version: Version,
    at: u64,
}

pub fn go_back(world: &World, id: Option<&str>) -> anyhow::Result<Value> {
    if runs::update_file(world).exists() {
        return hand_over(world, &["resume"]);
    }
    let earlier = earlier(world, id)?;
    let in_a_terminal = std::io::stdin().is_terminal();
    if !goes_ahead(in_a_terminal, || asked(&question(&earlier)?))? {
        return Ok(json!({}));
    }
    hand_over(world, &["go-back", "--kept", &earlier.id])
}

pub fn earlier(world: &World, id: Option<&str>) -> Result<Earlier, Problem> {
    runs::kept(world)
        .into_iter()
        .filter(|aside| is_wanted(aside, id))
        .filter_map(|aside| whole(world, aside))
        .max_by_key(|earlier| earlier.at)
        .ok_or_else(|| Problem::other("There's no earlier version to go back to."))
}

pub fn forget(world: &World, id: &str) -> anyhow::Result<()> {
    let _between_runs = state::lock_between_runs(world)?;
    let aside = runs::kept(world)
        .into_iter()
        .find(|aside| aside.id == id)
        .ok_or_else(|| Problem::other("Nothing is kept under that name."))?;
    runs::forget(world, &aside.id)
}

fn is_wanted(aside: &PutAside, id: Option<&str>) -> bool {
    let by_an_update = || {
        let kept = aside.kept.as_ref();
        kept.is_some_and(|kept| kept.made_by == Maker::Update)
    };
    id.map_or_else(by_an_update, |id| aside.id == id)
}

fn whole(world: &World, aside: PutAside) -> Option<Earlier> {
    let kept = aside.kept?;
    let version = checking::version_of(&aside.folder.join(APP)).ok()?;
    let is_whole = kept.version.as_ref() == Some(&version) && databases::are_in(&aside.folder);
    if !is_whole {
        world.log(&format!("{} isn't whole", aside.folder.display()));
    }
    is_whole.then_some(Earlier {
        id: aside.id,
        version,
        at: kept.at,
    })
}

fn goes_ahead(
    in_a_terminal: bool,
    typed: impl FnOnce() -> anyhow::Result<String>,
) -> anyhow::Result<bool> {
    if !in_a_terminal {
        return Ok(true);
    }
    let typed = typed()?.trim().to_lowercase();
    Ok(typed == "y" || typed == "yes")
}

fn asked(question: &str) -> anyhow::Result<String> {
    eprint!("{question} [y/N] ");
    let mut typed = String::new();
    std::io::stdin().read_line(&mut typed)?;
    Ok(typed)
}

fn question(earlier: &Earlier) -> anyhow::Result<String> {
    Ok(question_about(&earlier.version, &day(earlier.at)?))
}

fn day(at: u64) -> anyhow::Result<String> {
    let said = ran(tool("/bin/date").args(["-r", &at.to_string(), "+%-d %B"]))?;
    Ok(text(&said.stdout))
}

fn question_about(version: &Version, day: &str) -> String {
    format!(
        "Go back to Mozaic {version}? Mozaic restarts with your data as it was on {day}. \
         Conversations, workspaces, and settings from since then are put aside, and stay on this \
         Mac until you delete them. Files and commits in your projects stay."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_asks_only_in_a_terminal_and_goes_ahead_only_on_a_yes() {
        assert!(goes_ahead(false, || panic!("it asked")).unwrap());
        for (typed, goes) in [
            ("y\n", true),
            (" Yes \n", true),
            ("n\n", false),
            ("\n", false),
            ("", false),
            ("yesterday\n", false),
        ] {
            assert_eq!(
                goes_ahead(true, || Ok(typed.to_owned())).unwrap(),
                goes,
                "{typed:?}"
            );
        }
        assert!(goes_ahead(true, || anyhow::bail!("no input")).is_err());
    }

    #[test]
    fn the_question_says_the_version_and_from_when_your_data_is() {
        let asked = question_about(&Version::new(0, 2, 0), &day(1_768_478_400).unwrap());
        assert!(asked.starts_with(
            "Go back to Mozaic 0.2.0? Mozaic restarts with your data as it was on 15 January. "
        ));
    }
}
